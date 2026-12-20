use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::io;
use std::mem::{size_of, transmute_copy, zeroed};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Accessibility::{
    CUIAutomation8, TreeScope_Descendants, UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BSTR, GUID, HRESULT};

use crate::layout::{self, Entry, Input, Layout, MAX_WIDTH, Record, Slot};
use crate::{ROOT, is_valid_id, monitor_key};

/// MAXIMUM_WAIT_OBJECTS.
const MAX_WAIT: usize = 64;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn text(buf: &[u16]) -> String {
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn check(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

struct Handle(HANDLE);

// Kernel handles are not tied to the thread that opened them.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct Key(HKEY);

unsafe impl Send for Key {}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    fn create(parent: HKEY, path: &str) -> io::Result<Key> {
        let mut key = null_mut();
        let access = KEY_READ | KEY_WRITE;
        let path = wide(path);
        check(unsafe {
            RegCreateKeyExW(
                parent,
                path.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                access,
                null(),
                &mut key,
                null_mut(),
            )
        })?;
        Ok(Key(key))
    }

    fn open(&self, path: &str) -> Option<Key> {
        let mut key = null_mut();
        let path = wide(path);
        let status = unsafe { RegOpenKeyExW(self.0, path.as_ptr(), 0, KEY_READ, &mut key) };
        (status == ERROR_SUCCESS).then_some(Key(key))
    }

    /// Reads a value of exactly this type; anything else reads as missing.
    fn get<T: Default>(&self, sub: &str, name: &str, flags: REG_ROUTINE_FLAGS) -> Option<T> {
        let mut value = T::default();
        let mut size = size_of::<T>() as u32;
        let (sub, name) = (wide(sub), wide(name));
        let status = unsafe {
            RegGetValueW(
                self.0,
                sub.as_ptr(),
                name.as_ptr(),
                flags,
                null_mut(),
                &mut value as *mut T as *mut c_void,
                &mut size,
            )
        };
        (status == ERROR_SUCCESS).then_some(value)
    }

    fn dword(&self, sub: &str, name: &str) -> Option<u32> {
        self.get(sub, name, RRF_RT_REG_DWORD)
    }

    fn qword(&self, sub: &str, name: &str) -> Option<u64> {
        self.get(sub, name, RRF_RT_REG_QWORD)
    }

    fn set<T>(&self, sub: &str, name: &str, kind: REG_VALUE_TYPE, value: T) -> io::Result<()> {
        let (sub, name) = (wide(sub), wide(name));
        check(unsafe {
            RegSetKeyValueW(
                self.0,
                sub.as_ptr(),
                name.as_ptr(),
                kind,
                &value as *const T as *const c_void,
                size_of::<T>() as u32,
            )
        })
    }

    fn multi_sz(&self, name: &str) -> Vec<String> {
        let name = wide(name);
        let mut size = 0u32;
        let flags = RRF_RT_REG_MULTI_SZ;
        unsafe {
            if RegGetValueW(
                self.0,
                null(),
                name.as_ptr(),
                flags,
                null_mut(),
                null_mut(),
                &mut size,
            ) != ERROR_SUCCESS
            {
                return Vec::new();
            }
            let mut buf = vec![0u16; size as usize / 2 + 1];
            let status = RegGetValueW(
                self.0,
                null(),
                name.as_ptr(),
                flags,
                null_mut(),
                buf.as_mut_ptr() as *mut c_void,
                &mut size,
            );
            if status != ERROR_SUCCESS {
                return Vec::new();
            }
            buf.truncate(size as usize / 2);
            buf.split(|c| *c == 0)
                .filter(|s| !s.is_empty())
                .map(String::from_utf16_lossy)
                .collect()
        }
    }

    fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    buf.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }
}

fn started(process: HANDLE) -> Option<u64> {
    let mut t: [FILETIME; 4] = unsafe { zeroed() };
    let [created, exited, kernel, user] = &mut t;
    let ok = unsafe { GetProcessTimes(process, created, exited, kernel, user) } != 0;
    ok.then(|| u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
}

/// SPEC.md section 4.3. A process that is alive is pushed onto `handles` to wait on, unless
/// it is this one or cannot be waited on.
fn alive(pid: u32, start: u64, handles: &mut Vec<Handle>) -> bool {
    unsafe {
        let mut h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        let mut wait = true;
        if h.is_null() && GetLastError() == ERROR_ACCESS_DENIED {
            h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            wait = false;
        }
        if h.is_null() {
            // Running, but in another session or protected: there is nothing more to check.
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let h = Handle(h);
        let mut code = 0;
        let running = GetExitCodeProcess(h.0, &mut code) != 0 && code == STILL_ACTIVE as u32;
        if !running || started(h.0) != Some(start) {
            return false;
        }
        if wait && pid != GetCurrentProcessId() {
            handles.push(h);
        }
        true
    }
}

/// A registered widget. Dropping it unregisters it.
pub struct Widget {
    id: String,
    root: RefCell<Key>,
    key: RefCell<Key>,
    event: Handle,
    armed: Cell<bool>,
    start: u64,
    /// What `set_width` was given, to write again if the key is deleted.
    widths: RefCell<BTreeMap<String, (u32, u32)>>,
}

fn open(id: &str) -> io::Result<(Key, Key)> {
    let root = Key::create(HKEY_CURRENT_USER, ROOT)?;
    let key = Key::create(root.0, &format!(r"Widgets\{id}"))?;
    Ok((root, key))
}

fn announce(key: &Key, start: u64) -> io::Result<()> {
    // Started first: a reader that sees the new Pid must also see its start time.
    key.set("", "Started", REG_QWORD, start)?;
    key.set("", "Pid", REG_DWORD, unsafe { GetCurrentProcessId() })
}

fn write_width(key: &Key, monitor: &str, want: u32, min: u32) -> io::Result<()> {
    let sub = format!(r"Monitors\{monitor}");
    if key.dword(&sub, "Want") == Some(want) && key.dword(&sub, "Min") == Some(min) {
        return Ok(());
    }
    key.set(&sub, "Min", REG_DWORD, min)?;
    key.set(&sub, "Want", REG_DWORD, want)
}

impl Widget {
    /// Creates the protocol key if needed and writes `Pid` and `Started`.
    pub fn register(id: &str) -> io::Result<Widget> {
        if !is_valid_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid widget id {id:?}"),
            ));
        }
        let (root, key) = open(id)?;
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = Handle(event);
        let start = started(unsafe { GetCurrentProcess() }).ok_or_else(io::Error::last_os_error)?;
        announce(&key, start)?;
        Ok(Widget {
            id: id.to_string(),
            root: RefCell::new(root),
            key: RefCell::new(key),
            event,
            armed: Cell::new(false),
            start,
            widths: RefCell::new(BTreeMap::new()),
        })
    }

    /// Registers again after someone deleted the widget's `Pid` or the whole key
    /// (SPEC.md section 5).
    fn restore(&self) -> io::Result<()> {
        let (root, key) = open(&self.id)?;
        announce(&key, self.start)?;
        for (monitor, &(want, min)) in self.widths.borrow().iter() {
            write_width(&key, monitor, want, min)?;
        }
        *self.root.borrow_mut() = root;
        *self.key.borrow_mut() = key;
        self.armed.set(false);
        Ok(())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Publishes the width the widget wants on `monitor` and the least it can do with, in
    /// logical pixels. Writes only what changed.
    pub fn set_width(&self, monitor: &str, want: u32, min: u32) -> io::Result<()> {
        let want = want.clamp(1, MAX_WIDTH);
        let min = min.clamp(1, want);
        self.widths
            .borrow_mut()
            .insert(monitor.to_string(), (want, min));
        write_width(&self.key.borrow(), monitor, want, min)
    }

    /// Takes the widget off `monitor`.
    pub fn remove_monitor(&self, monitor: &str) -> io::Result<()> {
        self.widths.borrow_mut().remove(monitor);
        let sub = wide(&format!(r"Monitors\{monitor}"));
        match unsafe { RegDeleteTreeW(self.key.borrow().0, sub.as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }

    /// Publishes what [`Taskbar::measure`] found on `monitor`. Only the leader calls this.
    /// Writes only what changed.
    pub fn set_space(&self, monitor: &str, space: u32, reserved: u32) -> io::Result<()> {
        let sub = format!(r"Monitors\{monitor}");
        let root = self.root.borrow();
        for (name, value) in [("Reserved", reserved), ("Space", space)] {
            if root.dword(&sub, name) != Some(value) {
                root.set(&sub, name, REG_DWORD, value)?;
            }
        }
        Ok(())
    }

    /// Reads the registry. Changes made after this call end the next [`Widget::wait`].
    pub fn snapshot(&self) -> Snapshot {
        if self.key.borrow().dword("", "Pid").is_none() {
            let _ = self.restore();
        }
        if !self.armed.get() {
            let filter =
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC;
            let status = unsafe {
                RegNotifyChangeKeyValue(self.root.borrow().0, 1, filter, self.event.0, 1)
            };
            self.armed.set(status == ERROR_SUCCESS);
        }
        read(&self.root.borrow())
    }

    /// Waits until the registry changes or a widget in `snapshot` exits. Returns false on
    /// timeout.
    pub fn wait(&self, snapshot: &Snapshot, timeout: Duration) -> bool {
        let mut handles = vec![self.event.0];
        handles.extend(snapshot.processes.iter().take(MAX_WAIT - 1).map(|h| h.0));
        let ms = timeout.as_millis().min(u128::from(INFINITE - 1)) as u32;
        let r = unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, ms) };
        if r == WAIT_OBJECT_0 {
            self.armed.set(false);
        }
        r != WAIT_TIMEOUT
    }
}

impl Drop for Widget {
    fn drop(&mut self) {
        // A newer copy of the same widget may have registered since.
        let key = self.key.borrow();
        if key.dword("", "Pid") == Some(unsafe { GetCurrentProcessId() }) {
            for name in ["Pid", "Started"] {
                let name = wide(name);
                unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
            }
        }
    }
}

/// The registry as one widget saw it at one moment.
pub struct Snapshot {
    input: Input,
    processes: Vec<Handle>,
    /// Of the live widgets.
    pids: Vec<u32>,
}

impl Snapshot {
    pub fn input(&self) -> &Input {
        &self.input
    }

    pub fn layout(&self, monitor: &str) -> Layout {
        layout::compute(&self.input, monitor)
    }
}

fn read(root: &Key) -> Snapshot {
    let mut input = Input {
        order: root.multi_sz("Order"),
        ..Input::default()
    };
    let mut processes = Vec::new();
    let mut pids = Vec::new();
    if let Some(widgets) = root.open("Widgets") {
        for id in widgets.subkeys() {
            if !is_valid_id(&id) {
                continue;
            }
            let Some(w) = widgets.open(&id) else { continue };
            let pid = w.dword("", "Pid");
            let alive = match (pid, w.qword("", "Started")) {
                (Some(pid), Some(start)) => alive(pid, start, &mut processes),
                _ => false,
            };
            if alive {
                pids.extend(pid);
            }
            let monitors = w.open("Monitors").map_or_else(Vec::new, |m| {
                m.subkeys()
                    .into_iter()
                    .map(|name| Record {
                        want: m.dword(&name, "Want"),
                        min: m.dword(&name, "Min"),
                        monitor: name,
                    })
                    .collect()
            });
            input.widgets.push(Entry {
                id,
                alive,
                hidden: w.dword("", "Hidden"),
                monitors,
            });
        }
    }
    if let Some(monitors) = root.open("Monitors") {
        for name in monitors.subkeys() {
            if let Some(reserved) = monitors.dword(&name, "Reserved") {
                input.reserved.push((name.clone(), reserved));
            }
            if let Some(space) = monitors.dword(&name, "Space") {
                input.spaces.push((name, space));
            }
        }
    }
    Snapshot {
        input,
        processes,
        pids,
    }
}

/// The protocol's name for a monitor: its device path, made fit for a registry key.
// An HMONITOR is a handle, not memory: a stale one only makes the call fail.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn monitor_name(monitor: HMONITOR) -> String {
    let mut info: MONITORINFOEXW = unsafe { zeroed() };
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe {
        GetMonitorInfoW(
            monitor,
            &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
        )
    } == 0
    {
        return String::new();
    }
    let gdi = text(&info.szDevice);
    // Remote sessions have no display paths: the device name has to do.
    let path = device_path(&gdi).filter(|p| !p.is_empty()).unwrap_or(gdi);
    monitor_key(&path)
}

fn device_path(gdi: &str) -> Option<String> {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
            return None;
        }
        let mut paths = vec![zeroed::<DISPLAYCONFIG_PATH_INFO>(); np as usize];
        let mut modes = vec![zeroed::<DISPLAYCONFIG_MODE_INFO>(); nm as usize];
        let flags = QDC_ONLY_ACTIVE_PATHS;
        if QueryDisplayConfig(
            flags,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            null_mut(),
        ) != 0
        {
            return None;
        }
        for p in paths.iter().take(np as usize) {
            let mut src: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
            src.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0
                || text(&src.viewGdiDeviceName) != gdi
            {
                continue;
            }
            let mut dst: DISPLAYCONFIG_TARGET_DEVICE_NAME = zeroed();
            dst.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut dst.header) == 0 {
                return Some(text(&dst.monitorDevicePath));
            }
        }
        None
    }
}

/// The taskbar on one monitor.
#[derive(Clone, Debug)]
pub struct Taskbar {
    hwnd: isize,
    monitor: String,
}

/// What the leader measures, see [`Taskbar::measure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measure {
    /// Left edge of the tray, physical screen coordinates.
    pub tray_left: i32,
    /// Logical pixels between the app buttons and the tray.
    pub space: u32,
    /// Logical pixels of that next to the tray taken by programs outside the protocol.
    pub reserved: u32,
}

impl Taskbar {
    /// Visible taskbars, the main one first.
    pub fn all() -> Vec<Taskbar> {
        let mut bars = Vec::new();
        unsafe {
            let main = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if main.is_null() {
                return Vec::new();
            }
            bars.push(main);
            let class = wide("Shell_SecondaryTrayWnd");
            let mut prev: HWND = null_mut();
            loop {
                prev = FindWindowExW(null_mut(), prev, class.as_ptr(), null());
                if prev.is_null() {
                    break;
                }
                bars.push(prev);
            }
        }
        bars.into_iter()
            .filter(|b| unsafe { IsWindowVisible(*b) } != 0)
            .map(|b| Taskbar {
                hwnd: b as isize,
                monitor: monitor_name(unsafe { MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) }),
            })
            .collect()
    }

    /// The taskbar on the main monitor.
    pub fn main() -> Option<Taskbar> {
        Taskbar::all().into_iter().next()
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd as HWND
    }

    /// The monitor's name, as [`monitor_name`] gives it.
    pub fn monitor(&self) -> &str {
        &self.monitor
    }

    pub fn dpi(&self) -> u32 {
        match unsafe { GetDpiForWindow(self.hwnd()) } {
            0 => 96,
            dpi => dpi,
        }
    }

    /// Left edge of the notification area in physical screen coordinates. `None` on a
    /// taskbar without one, as on other monitors than the main one: use
    /// [`Taskbar::measure`] there.
    pub fn tray_left(&self) -> Option<i32> {
        let class = wide("TrayNotifyWnd");
        let tray = unsafe { FindWindowExW(self.hwnd(), null_mut(), class.as_ptr(), null()) };
        if tray.is_null() || unsafe { IsWindowVisible(tray) } == 0 {
            return None;
        }
        let mut r: RECT = unsafe { zeroed() };
        (unsafe { GetWindowRect(tray, &mut r) } != 0).then_some(r.left)
    }

    /// Finds the tray and the app buttons through UI Automation, and the windows of
    /// programs outside the protocol by the tray (SPEC.md section 7). `snapshot` tells
    /// which programs are widgets.
    ///
    /// Takes tens of milliseconds and waits for Explorer, which may in turn wait for the
    /// windows in its taskbar. Call it from a thread that owns none of them. It keeps a UI
    /// Automation client for that thread and leaves COM initialized there.
    pub fn measure(&self, snapshot: &Snapshot) -> Option<Measure> {
        let parts = uia::parts(self.hwnd())?;
        let mut bar: RECT = unsafe { zeroed() };
        unsafe { GetWindowRect(self.hwnd(), &mut bar) };
        let dpi = self.dpi();
        let tray_left = self
            .tray_left()
            .or_else(|| parts.iter().filter(|p| p.tray).map(|p| p.rect.left).min())
            .unwrap_or(bar.right - (8 * dpi as i32 + 48) / 96);
        let apps_right = parts
            .iter()
            .filter(|p| !p.tray && p.rect.left < tray_left)
            .map(|p| p.rect.right)
            .max()
            .unwrap_or(bar.left);
        Some(Measure {
            tray_left,
            space: layout::to_logical(tray_left - apps_right, dpi),
            reserved: reserved(self.hwnd(), tray_left, dpi, &snapshot.pids),
        })
    }

    /// Where `slot` goes, in screen coordinates. A window inside the taskbar converts them
    /// with `MapWindowPoints`.
    pub fn rect(&self, tray_left: i32, slot: &Slot) -> RECT {
        let mut bar: RECT = unsafe { zeroed() };
        unsafe { GetWindowRect(self.hwnd(), &mut bar) };
        let (left, right) = layout::to_physical(tray_left, self.dpi(), slot);
        RECT {
            left,
            top: bar.top,
            right,
            bottom: bar.bottom,
        }
    }
}

fn process(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

/// Formally visible, but not shown, like the windows of suspended store apps.
fn cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    let r = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut v).cast(), 4) };
    r == 0 && v != 0
}

/// Logical pixels next to the tray taken by programs outside the protocol (SPEC.md
/// section 7.3). `live` holds the process ids of the live widgets.
fn reserved(bar: HWND, tray: i32, dpi: u32, live: &[u32]) -> u32 {
    let px = |d: i32| (d * dpi as i32 + 48) / 96;
    let explorer = process(bar);
    let mut b: RECT = unsafe { zeroed() };
    unsafe { GetWindowRect(bar, &mut b) };
    let mut foreign = Vec::new();
    let mut consider = |w: HWND| {
        let pid = process(w);
        let mut r: RECT = unsafe { zeroed() };
        if pid == explorer
            || live.contains(&pid)
            || unsafe { IsWindowVisible(w) } == 0
            || unsafe { GetWindowRect(w, &mut r) } == 0
        {
            return;
        }
        let inside =
            r.left >= b.left && r.right <= b.right && r.top >= b.top && r.bottom <= b.bottom;
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        if inside
            && width >= px(8)
            && height >= px(8)
            && width <= (b.right - b.left) / 3
            && !cloaked(w)
        {
            foreign.push(r);
        }
    };
    unsafe {
        let mut w = GetWindow(bar, GW_CHILD);
        while !w.is_null() {
            consider(w);
            w = GetWindow(w, GW_HWNDNEXT);
        }
        // Topmost windows come first. The cap guards against the order changing during
        // the walk.
        let mut w = GetTopWindow(null_mut());
        for _ in 0..1000 {
            if w.is_null() || GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
                break;
            }
            consider(w);
            w = GetWindow(w, GW_HWNDNEXT);
        }
    }
    let mut edge = tray;
    while let Some(left) = foreign
        .iter()
        .filter(|r| r.left < edge && (r.right - edge).abs() <= px(12))
        .map(|r| r.left)
        .min()
    {
        edge = left;
    }
    layout::to_logical(tray - edge, dpi)
}

mod uia {
    //! The few UI Automation calls the leader needs, made through vtable slots, as
    //! windows-sys has no COM interfaces. Slot numbers are from UIAutomationClient.h.

    use super::*;
    use std::cell::RefCell;

    const IID_IUIAUTOMATION: GUID = GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);
    const IID_IUIAUTOMATION2: GUID = GUID::from_u128(0x34723aff_0c9d_49d0_9896_7ab52df8cd8a);

    const TRAY_ICON: &str = "SystemTrayIcon";
    const OBSTACLES: [&str; 4] = [
        "StartButton",
        "SearchButton",
        "TaskViewButton",
        "WidgetsButton",
    ];
    const APP_BUTTON: &str = "Taskbar.TaskListButtonAutomationPeer";
    /// Explorer can hang; without a limit a call may wait for minutes.
    const TIMEOUT_MS: u32 = 2000;

    pub struct Part {
        pub tray: bool,
        pub rect: RECT,
    }

    struct Com(*mut c_void);

    impl Com {
        unsafe fn slot<F>(&self, i: usize) -> F {
            unsafe { transmute_copy(&*(*(self.0 as *const *const usize)).add(i)) }
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { self.slot(2) };
            unsafe { release(self.0) };
        }
    }

    fn com(hr: HRESULT, p: *mut c_void) -> Option<Com> {
        (hr >= 0 && !p.is_null()).then_some(Com(p))
    }

    #[repr(C)]
    struct Variant {
        vt: u16,
        reserved: [u16; 3],
        value: *mut c_void,
        extra: *mut c_void,
    }

    const VT_BSTR: u16 = 8;

    struct Str(BSTR);

    impl Drop for Str {
        fn drop(&mut self) {
            unsafe { SysFreeString(self.0) };
        }
    }

    struct Apartment(bool);

    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    type SetU32 = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    type FromHandle = unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT;
    type Make = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type PropertyCondition =
        unsafe extern "system" fn(*mut c_void, i32, Variant, *mut *mut c_void) -> HRESULT;
    type OrCondition = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT;
    type AddProperty = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;
    type FindAll = unsafe extern "system" fn(
        *mut c_void,
        i32,
        *mut c_void,
        *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT;
    type Length = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;
    type Element = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT;
    type GetStr = unsafe extern "system" fn(*mut c_void, *mut BSTR) -> HRESULT;
    type GetRect = unsafe extern "system" fn(*mut c_void, *mut RECT) -> HRESULT;

    unsafe fn condition(uia: &Com, property: i32, value: &str) -> Option<Com> {
        unsafe {
            let s = Str(SysAllocString(wide(value).as_ptr()));
            let v = Variant {
                vt: VT_BSTR,
                reserved: [0; 3],
                value: s.0 as *mut c_void,
                extra: null_mut(),
            };
            let mut out = null_mut();
            let hr = uia.slot::<PropertyCondition>(23)(uia.0, property, v, &mut out);
            com(hr, out)
        }
    }

    /// The client with its search condition and cache request. Making them costs more than
    /// a search, so each thread keeps its own.
    struct Client {
        uia: Com,
        cond: Com,
        cache: Com,
    }

    thread_local! {
        // Clippy asks for the const block that is already there.
        #[allow(clippy::missing_const_for_thread_local)]
        static CLIENT: RefCell<Option<Client>> = const { RefCell::new(None) };
    }

    unsafe fn client() -> Option<Client> {
        unsafe {
            let apartment = Apartment(CoInitializeEx(null(), COINIT_MULTITHREADED as u32) >= 0);
            let mut p = null_mut();
            let hr = CoCreateInstance(
                &CUIAutomation8,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IUIAUTOMATION,
                &mut p,
            );
            let uia = com(hr, p)?;
            let mut p = null_mut();
            if let Some(u2) = com(uia.slot::<Query>(0)(uia.0, &IID_IUIAUTOMATION2, &mut p), p) {
                u2.slot::<SetU32>(61)(u2.0, TIMEOUT_MS);
                u2.slot::<SetU32>(63)(u2.0, TIMEOUT_MS);
            }

            let mut cond = condition(&uia, UIA_ClassNamePropertyId, APP_BUTTON)?;
            for id in std::iter::once(TRAY_ICON).chain(OBSTACLES) {
                let one = condition(&uia, UIA_AutomationIdPropertyId, id)?;
                let mut p = null_mut();
                cond = com(uia.slot::<OrCondition>(28)(uia.0, cond.0, one.0, &mut p), p)?;
            }
            let mut p = null_mut();
            let cache = com(uia.slot::<Make>(20)(uia.0, &mut p), p)?;
            for property in [UIA_BoundingRectanglePropertyId, UIA_AutomationIdPropertyId] {
                if cache.slot::<AddProperty>(3)(cache.0, property) < 0 {
                    return None;
                }
            }
            // The client needs COM for as long as the thread keeps it.
            std::mem::forget(apartment);
            Some(Client { uia, cond, cache })
        }
    }

    pub fn parts(bar: HWND) -> Option<Vec<Part>> {
        CLIENT.with(|client| {
            let mut client = client.borrow_mut();
            if client.is_none() {
                *client = unsafe { self::client() };
            }
            unsafe { find(client.as_ref()?, bar) }
        })
    }

    unsafe fn find(client: &Client, bar: HWND) -> Option<Vec<Part>> {
        let Client { uia, cond, cache } = client;
        unsafe {
            let mut p = null_mut();
            let root = com(uia.slot::<FromHandle>(6)(uia.0, bar, &mut p), p)?;
            let mut p = null_mut();
            let hr =
                root.slot::<FindAll>(8)(root.0, TreeScope_Descendants, cond.0, cache.0, &mut p);
            let all = com(hr, p)?;
            let mut n = 0;
            if all.slot::<Length>(3)(all.0, &mut n) < 0 {
                return None;
            }
            let mut out = Vec::new();
            for i in 0..n {
                let mut p = null_mut();
                let Some(e) = com(all.slot::<Element>(4)(all.0, i, &mut p), p) else {
                    continue;
                };
                let mut rect: RECT = zeroed();
                let mut id: BSTR = null();
                if e.slot::<GetRect>(75)(e.0, &mut rect) < 0
                    || e.slot::<GetStr>(61)(e.0, &mut id) < 0
                {
                    continue;
                }
                let id = Str(id);
                if rect.right <= rect.left || rect.bottom <= rect.top {
                    continue;
                }
                let tray = !id.0.is_null()
                    && String::from_utf16_lossy(std::slice::from_raw_parts(
                        id.0,
                        SysStringLen(id.0) as usize,
                    )) == TRAY_ICON;
                out.push(Part { tray, rect });
            }
            Some(out)
        }
    }
}
