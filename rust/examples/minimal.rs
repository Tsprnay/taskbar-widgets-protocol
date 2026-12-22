//! A widget that shows a word on the main taskbar and takes its place in the layout.
//! Right-click it to quit.

fn main() {
    #[cfg(windows)]
    widget::run();
    #[cfg(not(windows))]
    eprintln!("This example runs on Windows only.");
}

#[cfg(windows)]
mod widget {
    use std::ptr::{null, null_mut};
    use std::sync::{Mutex, atomic::AtomicBool, atomic::Ordering};
    use std::time::Duration;
    use taskbar_widgets::{Measurer, Place, Slot, Taskbar, Widget, layout::GAP};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::core::{PCWSTR, w};

    const ID: &str = "example.minimal";
    const WANT: u32 = 120;
    const MIN: u32 = 60;
    const CLASS: PCWSTR = w!("TaskbarWidgets.Minimal");

    /// Where the window goes, from the worker thread to the window's thread.
    static PLACE: Mutex<Option<RECT>> = Mutex::new(None);
    static STOP: AtomicBool = AtomicBool::new(false);

    pub fn run() {
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let Some(bar) = Taskbar::main() else { return };
        let hwnd = unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: CreateSolidBrush(0x00403020),
                lpszClassName: CLASS,
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            // A window floating over the taskbar. One inside it, as a child of the taskbar,
            // has to be layered, and that needs an app manifest that declares Windows 10.
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            CreateWindowExW(
                ex,
                CLASS,
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            ) as isize
        };
        if hwnd == 0 {
            return;
        }
        let worker = std::thread::spawn(move || follow(bar, hwnd));
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&msg);
            }
        }
        STOP.store(true, Ordering::Relaxed);
        let _ = worker.join();
    }

    /// Runs off the window's thread: measuring waits for Explorer.
    fn follow(bar: Taskbar, hwnd: isize) {
        let Ok(widget) = Widget::register(ID) else {
            return;
        };
        let monitor = bar.monitor();
        let _ = widget.set_width(monitor, WANT, MIN);
        let mut measurer = Measurer::default();
        while !STOP.load(Ordering::Relaxed) {
            let snapshot = widget.snapshot();
            let layout = snapshot.layout(monitor);
            let mut tray_left = bar.tray_left();
            if layout.is_leader(ID) || tray_left.is_none() {
                if let Some(m) = measurer.update(&bar, &snapshot) {
                    tray_left = Some(m.tray_left);
                    if layout.is_leader(ID) {
                        let _ = widget.set_space(monitor, m.space, m.reserved);
                    }
                }
            }
            let slot = match layout.place(ID) {
                Place::At(slot) => Some(slot),
                // No layout yet: right next to the tray, as before the protocol.
                Place::Unknown => Some(Slot {
                    id: ID.into(),
                    offset: GAP,
                    width: WANT,
                }),
                Place::Hidden => None,
            };
            *PLACE.lock().unwrap() = slot.zip(tray_left).map(|(s, t)| bar.rect(t, &s));
            unsafe { PostMessageW(hwnd as HWND, WM_APP, 0, 0) };
            // The tray and the app buttons move without telling anyone: look again soon.
            widget.wait(&snapshot, Duration::from_secs(1));
        }
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_APP => {
                    if let Some(r) = *PLACE.lock().unwrap() {
                        let (x, y, w, h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
                        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                        SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, flags);
                    } else {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    InvalidateRect(hwnd, null(), 1);
                    0
                }
                WM_PAINT => {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut r: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut r);
                    SetBkMode(dc, TRANSPARENT as i32);
                    SetTextColor(dc, 0x00FFFFFF);
                    let format = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
                    DrawTextW(dc, w!("minimal"), -1, &mut r, format);
                    EndPaint(hwnd, &ps);
                    0
                }
                WM_RBUTTONUP => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    }
}
