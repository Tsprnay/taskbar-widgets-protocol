# Taskbar Widgets protocol, version 1

Programs that put a widget into the Windows 11 taskbar use this protocol to share it. Each
widget publishes how wide it wants to be. All widgets read the same values from the
registry and run the same algorithm, so each one finds its own place without asking the
others. There is no coordinator process.

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY are to be read as described in
[RFC 2119](https://www.rfc-editor.org/rfc/rfc2119).

## 1. Terms

- **Widget**: a program that shows something in the taskbar and follows this protocol.
- **Manager**: a program that installs widgets and lets the user order and hide them. A
  manager is optional; the user can do its job with `regedit`.
- **Tray**: the notification area at the right end of the taskbar, with the clock.
- **Logical pixel**: a pixel at 100 % display scale. At a DPI of `d`, one logical pixel is
  `d / 96` physical pixels. All widths in the registry are in logical pixels.
- **Live widget**: a widget that is running, see section 4.3.

A widget MUST be per-monitor DPI aware (`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`), so
that the coordinates it reads and sets are physical pixels.

## 2. Manifest

A widget's repository holds `taskbar-widget.json` in its root. Managers and catalogs read
it to install the widget and to show it before it has run. The widget itself does not
read it. [`schema/taskbar-widget.schema.json`](schema/taskbar-widget.schema.json) is its
JSON Schema.

| Field | Required | Meaning |
| --- | --- | --- |
| `protocol` | yes | `1` |
| `id` | yes | The widget id, section 4.1. |
| `name`, `summary` | yes | Objects from a language tag (`en`, `pt-BR`) to text. `en` is required. |
| `author` | yes | The author's name. |
| `repo` | yes | `https://github.com/<owner>/<repo>` |
| `license` | yes | An SPDX license expression. |
| `platforms` | yes | A list. Version 1 knows only `win11-x64`. |
| `install.winget` | no | The winget package id. |
| `install.release` | if there is no `install.winget` | `asset`: file name in the latest GitHub release. `checksums`: file in the same release with SHA-256 sums in `sha256sum` format. |
| `layout.minWidth`, `layout.prefWidth` | yes | Logical pixels, 1 to 600, `minWidth` <= `prefWidth`. Used while the widget has not run yet. |
| `commands.settings`, `commands.quit` | no | Command-line arguments, as a list of strings, that open the settings or make a running copy quit. |

A manager that installs from a release MUST check the asset against `checksums` before
it runs it.

```json
{
  "protocol": 1,
  "id": "tsprnay.barograph",
  "name": { "en": "Barograph" },
  "summary": { "en": "CPU, memory, disk, network and GPU graphs right on the taskbar" },
  "author": "Tsprnay",
  "repo": "https://github.com/Tsprnay/barograph",
  "license": "GPL-3.0-or-later",
  "platforms": ["win11-x64"],
  "install": {
    "winget": "Tsprnay.Barograph",
    "release": { "asset": "Barograph.exe", "checksums": "SHA256SUMS.txt" }
  },
  "layout": { "minWidth": 48, "prefWidth": 160 }
}
```

## 3. Registry

Everything lives under one key, written without administrator rights:

```
HKEY_CURRENT_USER\Software\TaskbarWidgets\v1
```

| Path under `v1` | Type | Written by | Meaning |
| --- | --- | --- | --- |
| `Order` | `REG_MULTI_SZ` | manager or user | Widget ids, from the tray outwards (right to left). |
| `Widgets\<id>\Pid` | `REG_DWORD` | the widget | Its process id. |
| `Widgets\<id>\Started` | `REG_QWORD` | the widget | Its process creation time, section 4.3. |
| `Widgets\<id>\Hidden` | `REG_DWORD` | manager or user | `1`: the user hid the widget. |
| `Widgets\<id>\Monitors\<monitor>\Want` | `REG_DWORD` | the widget | The width it wants now on that monitor. |
| `Widgets\<id>\Monitors\<monitor>\Min` | `REG_DWORD` | the widget | The least width it can do with. |
| `Monitors\<monitor>\Space` | `REG_DWORD` | the leader | Free width between the app buttons and the tray, section 7.2. |
| `Monitors\<monitor>\Reserved` | `REG_DWORD` | the leader | Width next to the tray taken by programs outside the protocol, section 7.3. |

`<id>` is a widget id (section 4.1), `<monitor>` a monitor name (section 4.2).

A widget MUST write only under its own `Widgets\<id>` and, when it is the leader,
`Space` and `Reserved` under `Monitors\<monitor>`. It MUST NOT write `Order` or `Hidden`.

A widget MUST write a value only when it differs from what is stored. Each write wakes up
every other widget; writing the same value again on every wake-up makes widgets wake
each other forever.

### 3.1 Reading

Readers MUST accept anything stored there and MUST NOT fail on it. A value of the wrong
type reads as missing. Subkeys under `Widgets` whose name is not a valid id are ignored.
After reading, values are brought into range:

| Value | Rule |
| --- | --- |
| `Order` | Ids are compared byte for byte. An id that appears twice counts at its first place. Ids without a widget are skipped. |
| `Want` | Missing or `0`: the widget is not on that monitor. Above 600: 600. |
| `Min` | Missing: equal to `Want`. `0`: 1. Above `Want`: equal to `Want`. |
| `Hidden` | Only `1` hides. Anything else, or missing, does not. |
| `Pid`, `Started` | Either missing: the widget is not live. |
| `Space` | Missing: the monitor has no layout yet. |
| `Reserved` | Missing: 0. |

A widget writes `Want` in 1..600 and `Min` in 1..`Want`.

## 4. Widgets and processes

### 4.1 Ids

A widget id is `author.name`: two parts of lowercase ASCII letters, digits and `-`,
joined by one `.`, at most 64 bytes in all. In regular-expression form
`^[a-z0-9-]+\.[a-z0-9-]+$`. Example: `tsprnay.barograph`.

Registry key names ignore case, ids do not: a key named `Tsprnay.Barograph` is not a
valid id and is ignored.

### 4.2 Monitor names

A monitor is named by its device path, so that the name follows the physical monitor and
port and does not change when Windows renumbers displays.

1. Find the monitor's GDI device name (`MONITORINFOEXW.szDevice`, such as `\\.\DISPLAY1`).
2. In `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)`, find the path whose source has that
   device name (`DISPLAYCONFIG_SOURCE_DEVICE_NAME.viewGdiDeviceName`) and take its
   target's `DISPLAYCONFIG_TARGET_DEVICE_NAME.monitorDevicePath`. If there is none or it
   is empty (in remote sessions), use the GDI device name instead.
3. Drop a leading `\\?\` or `\\.\`.
4. Go through the rest one UTF-16 code unit at a time: `\` becomes `#`, `A` to `Z` become
   lowercase, other units from 0x20 to 0x7E stay, any other unit becomes `_`.
5. Keep at most the first 255 characters.

Example: `\\?\DISPLAY#DEL41A8#5&1c0f2d4b&0&UID4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}`
becomes `display#del41a8#5&1c0f2d4b&0&uid4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}`.

### 4.3 Liveness

A widget that crashed leaves its `Pid` behind, and Windows reuses process ids. So a widget
writes the creation time of its process next to it: `Started` is the `lpCreationTime`
that `GetProcessTimes` reports for the process, as a 64-bit `FILETIME`
(`dwHighDateTime << 32 | dwLowDateTime`).

A widget is **live** when all of these hold:

1. `Pid` and `Started` are both present.
2. `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, Pid)` succeeds.
3. `GetExitCodeProcess` gives `STILL_ACTIVE`.
4. `GetProcessTimes` gives a creation time equal to `Started`.

If `OpenProcess` fails with `ERROR_ACCESS_DENIED`, the process exists but cannot be
checked (another session, a protected process): the widget counts as live. Any other
failure means it is not live.

## 5. Widget loop

1. **Start.** Create `v1` and `Widgets\<id>` if they are missing. Write `Started`, then
   `Pid`. For each monitor the widget shows on, write `Min` and `Want`. A widget MUST
   NOT run twice for the same user session.
2. **Watch.** Call `RegNotifyChangeKeyValue` on `v1` with `bWatchSubtree = TRUE`, the
   filter `REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET` and an event. Arm it again
   before each read, so that no change between two reads is missed. A widget that cannot
   do this (for example Electron without a native module) MUST read the registry at least
   once a second instead.
3. **Lay out.** On each change, read the registry and compute the layout of each monitor
   (section 6). If the widget's own `Pid` is missing, the user or a manager deleted it
   or the whole key: open the keys again and repeat step 1 before laying out. If it is
   the leader of a monitor, measure it (section 7). Move the window to its place.
4. **Notice what the registry does not tell.** A widget that exits does not change the
   registry. A widget SHOULD wait on the process handles of the other live widgets along
   with the registry event, and MUST otherwise read again at least every 2 seconds. The
   tray also moves without notice when its icons or the clock change: a widget MUST check
   the tray's position (section 7.1) at least every 2 seconds, or every 5 seconds where
   only UI Automation finds it.
5. **Change width.** When the widget needs another width, write the new `Min` and `Want`
   (only if they changed, section 3). When it stops showing on a monitor, delete its
   `Monitors\<monitor>` key.
6. **Exit.** Delete `Pid` and `Started`, but only if `Pid` still holds the widget's own
   process id: a new copy may have started already. `Want` and `Min` MAY stay.

A widget whose `Place` is `Hidden` (section 6.3) MUST hide its window on that monitor.

## 6. Layout

The layout is computed per monitor. It uses integers only and has one result for one
input, so all widgets agree on it to the pixel.

Constants: `GAP = 4`, `MAX_WIDTH = 600`, `MAX_LIVE = 64`.

### 6.1 Live widgets and the leader

```
live = []
for id in Order, skipping ids seen before in Order:
    if widget id is usable on this monitor: append it
for each widget not in Order, by id, compared byte for byte:
    if it is usable on this monitor: append it
keep the first MAX_LIVE entries of live
leader = live[0], or none if live is empty
```

A widget is usable on a monitor when it is live (section 4.3), `Hidden` is not `1`, and it
has `Want` for that monitor after the rules of section 3.1. Its `want` and `min` are the
values after those rules.

The leader is chosen whether or not the monitor has `Space`.

### 6.2 Widths

If the monitor has no `Space`, the layout stops here: there are live widgets and a
leader, but no places. Otherwise the widgets share what `Reserved` leaves of it:

```
free = Space - Reserved, or 0 if Reserved > Space
n = len(live)
while not fit(live[0..n]):
    n = n - 1
squeezed = live[n..]

fit(w):                                  # w: list of (want, min)
    if w is empty: width = []; return true
    avail = free - GAP * (len(w) + 1)
    if avail < 0: return false
    if sum(want) <= avail: width = want; return true
    if sum(min) > avail: return false
    deficit = sum(want) - avail
    flex = sum(want) - sum(min)          # > 0 here
    for i: cut[i] = floor(deficit * (want[i] - min[i]) / flex)
    rest = deficit - sum(cut)            # 0 <= rest < len(w)
    for i from len(w) - 1 down to 0, while rest > 0:
        if want[i] - min[i] > cut[i]:
            cut[i] = cut[i] + 1
            rest = rest - 1
    width[i] = want[i] - cut[i]
    return true
```

In words: when everything fits, each widget gets `Want`. Otherwise each widget gives up
a share of the missing width in proportion to `Want - Min`, rounded down, and the pixels
left over are taken one each from the widgets farthest from the tray that still have room.
One pass is always enough. When even the `Min` widths do not fit, widgets are left out
from the far end until the rest fit. `GAP` is kept between the tray (or the reserved
width) and the first widget, between neighbours, and after the last one.

Intermediate values need 64 bits.

### 6.3 Places

```
offset = Reserved + GAP
for i in 0..n:
    slot[i] = (live[i], offset, width[i])
    offset = offset + width[i] + GAP
```

`offset` is the distance in logical pixels from the left edge of the tray to the
widget's right edge.

For one widget the result is one of:

- `At(slot)`: it is in a slot.
- `Unknown`: it is live but the monitor has no `Space`. The widget places itself the way
  it did before it supported the protocol.
- `Hidden`: it is squeezed out, hidden by the user, or not on this monitor.

### 6.4 Physical pixels

Only the very last step uses physical pixels. With `tray` the physical x of the tray's
left edge (section 7) and `dpi` the monitor's DPI (`GetDpiForWindow` of the taskbar):

```
px(d) = floor((d * dpi + 48) / 96)       # d >= 0
right = tray - px(offset)
left  = tray - px(offset + width)
```

The window covers `left <= x < right`, the full height of the taskbar. Both edges go
through the same function, so a logical edge shared by two rectangles lands on the same
pixel at every DPI and no rounding opens a gap or makes an overlap.

Example at 125 % (`dpi = 120`), `tray = 3011`: a slot with `offset = 4, width = 37` gives
`px(4) = 5`, `px(41) = 51`, so `left = 2960, right = 3006`. The next slot, `offset = 45`,
has its right edge at `3011 - px(45) = 2955`: the 4 logical pixels of the gap are 5
physical ones.

### 6.5 Example

`Order` is `tsprnay.barograph`, `example.clock`, `example.weather`, all live, with
`Want`/`Min` of 160/48, 120/80 and 100/90, `Space = 200` and no `Reserved`.

- All three: `avail = 200 - 16 = 184`, but `sum(min) = 218`. `example.weather` is left out.
- Two: `avail = 188`, `sum(want) = 280`, `sum(min) = 128`. `deficit = 92`, `flex = 152`.
  `cut = floor(92 * 112 / 152), floor(92 * 40 / 152) = 67, 24`, `rest = 1`, taken from
  `example.clock`: `cut = 67, 25`.
- Widths 93 and 95, offsets 4 and 101.

## 7. The leader

The leader of a monitor measures the free space there and writes it to `Space` and
`Reserved`. Any
widget can be the leader, so each one MUST be able to measure. When the leader exits,
the next widget in the layout sees on its next read that it now comes first and takes
over; until it writes, the last `Space` stays in use.

### 7.1 The tray

The left edge of the tray is the left edge of the `TrayNotifyWnd` child of the taskbar
window (`Shell_TrayWnd`, or `Shell_SecondaryTrayWnd` on other monitors). Where there is
no visible `TrayNotifyWnd`, it is the leftmost left edge of the UI Automation elements
with the automation id `SystemTrayIcon`. Where there are none either, it is the taskbar's
right edge less `px(8)`.

### 7.2 Space

Windows 11 draws the taskbar buttons without windows of their own, so the leader finds
them with UI Automation:

1. From `ElementFromHandle` of the taskbar window, find all descendants whose class name
   is `Taskbar.TaskListButtonAutomationPeer` (app buttons) or whose automation id is one
   of `StartButton`, `SearchButton`, `TaskViewButton`, `WidgetsButton`,
   `SystemTrayIcon`. Skip elements with an empty bounding rectangle.
2. `apps` is the largest right edge among the elements other than `SystemTrayIcon` whose
   left edge is left of the tray. With none, it is the taskbar's left edge.
3. `Space = floor((tray - apps) * 96 / dpi)`, or 0 if `tray <= apps`.

The UI Automation calls wait for Explorer, and Explorer may wait for windows inside its
taskbar. They MUST NOT run on a thread that owns such a window. Connection and
transaction timeouts of 2 seconds (`IUIAutomation2`) keep a hung Explorer from blocking
the leader for long.

### 7.3 Reserved

Programs that do not follow the protocol may stand next to the tray as well. The leader
measures how much room they take there, and the layout starts after it. Once such a
program follows the protocol, its windows no longer count and `Reserved` drops by itself.

A foreign window is a visible window that DWM does not cloak (`DWMWA_CLOAKED`), of a
process that is neither the taskbar's nor a live widget's (section 4.3), and that is
either a child of the taskbar window or a top-level window with `WS_EX_TOPMOST`. It lies
entirely within the taskbar's rectangle, is at least `px(8)` wide and high, and is at most
a third as wide as the taskbar.

```
edge = tray
repeat:
    near = foreign windows with left < edge and |right - edge| <= px(12)
    if near is empty: stop
    edge = the smallest left among near
Reserved = floor((tray - edge) * 96 / dpi)
```

### 7.4 When to measure

A measure makes Explorer walk its whole taskbar, so the leader measures when something it
depends on changed, and seldom otherwise. It MUST measure:

- when it becomes the leader and has not measured the monitor yet;
- when one of the things listed below changed;
- once more, 1 second or a little later, after such a change, as Explorer animates its
  buttons;
- at least every 30 seconds in any case. Some changes give no other sign, such as an app
  pinned to the taskbar or a longer label on a button.

What a measure depends on:

- the taskbar window, its rectangle and its DPI;
- the left edge of the tray (section 7.1);
- the process ids of the live widgets;
- the windows that may have an app button: visible top-level windows without
  `WS_EX_TOOLWINDOW` that have no owner or have `WS_EX_APPWINDOW`. For each, its monitor
  and whether it is cloaked;
- the windows that may count as foreign (section 7.3): visible children of the taskbar
  window and topmost windows, within the taskbar's rectangle, of other processes than the
  taskbar's and the live widgets'. For each, its rectangle and whether it is cloaked.

The leader SHOULD check these once a second, and MUST at least every 5 seconds. Where
only UI Automation finds the tray, it can keep the tray element of the last measure and
read its `CurrentBoundingRectangle`, which is one call instead of a search. A leader MAY
skip all this and measure at least every 5 seconds instead.

After a measure that failed, the leader SHOULD try again a second later. It writes `Space`
and `Reserved` only when they changed.

## 8. Compatibility

- If `v1` does not exist, the first widget to start creates it.
- Programs that do not follow the protocol take no part in the layout. A widget MUST NOT
  step aside for them on its own while the layout gives it a slot. The leader makes room
  for those that stand next to the tray (section 7.3).
- Later versions that change these rules in a way older widgets cannot follow use a new
  key, `v2`, next to `v1`. Additions that older widgets can ignore stay in `v1`.

## 9. Test vectors

[`test-vectors`](test-vectors) holds inputs and the layout each must give. An
implementation of section 6 passes all of them.
