# Taskbar Widgets protocol

[![CI](https://github.com/Tsprnay/taskbar-widgets-protocol/actions/workflows/ci.yml/badge.svg)](https://github.com/Tsprnay/taskbar-widgets-protocol/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/taskbar-widgets.svg)](https://crates.io/crates/taskbar-widgets)

Lets programs that live in the Windows 11 taskbar stand side by side, in the order the user
picked, without covering each other.

Each taskbar widget finds its own place and hopes nobody else is there. With two of them,
one covers the other, or they keep pushing each other along the bar. Under this protocol
every widget writes in the registry how wide it wants to be, and all of them run the same
layout over the same values. They end up in the same places without talking to each other,
and no extra program has to run.

## How it works

- Each widget writes its process id and, for each monitor, the width it wants and the least
  it can do with, under `HKCU\Software\TaskbarWidgets\v1`.
- The first widget in the order measures the free space between the app buttons and the
  tray, and writes it down. Programs that do not support the protocol and already stand by
  the tray keep their place: the widgets line up after them.
- Every widget reads all of this and computes the same layout: from the tray outwards,
  shrunk in proportion when space is short, the last ones left out when even that is not
  enough.
- The user, or a manager program, sets the order and hides widgets in the same key.

All of this also runs when there is only one widget. The check once a second is light; the
full measuring runs only when something changed, or every 30 seconds.

A widget that crashes is noticed by its dead process. The details are in [SPEC.md](SPEC.md).

## Support it in your widget

### Rust

```toml
[dependencies]
taskbar-widgets = "1"
```

```rust
use std::time::Duration;
use taskbar_widgets::{Measurer, Place, Taskbar, Widget};

let bar = Taskbar::main().unwrap();
let widget = Widget::register("author.name")?;
widget.set_width(bar.monitor(), 160, 48)?;
let mut measurer = Measurer::default();
loop {
    let snapshot = widget.snapshot();
    let layout = snapshot.layout(bar.monitor());
    if layout.is_leader(widget.id()) {
        if let Some(m) = measurer.update(&bar, &snapshot) {
            widget.set_space(bar.monitor(), m.space, m.reserved)?;
        }
    }
    if let (Place::At(slot), Some(tray)) = (layout.place(widget.id()), bar.tray_left()) {
        let rect = bar.rect(tray, &slot);
        // Move the window to rect.
    }
    widget.wait(&snapshot, Duration::from_secs(1));
}
```

Run this loop on a thread of its own: measuring waits for Explorer. A complete widget in
150 lines is in [`rust/examples/minimal.rs`](rust/examples/minimal.rs); `cargo run
--example minimal` in `rust` puts it on the taskbar, right-click quits.

### C and C++

Copy [`c/taskbar_widgets.h`](c/taskbar_widgets.h) into your project. It is a single-file
library: define `TASKBAR_WIDGETS_IMPLEMENTATION` in one C or C++ file before including it.
The same loop in C is at the top of the file.

### Other languages

Follow [SPEC.md](SPEC.md) and check your layout code against
[`test-vectors`](test-vectors). Where `RegNotifyChangeKeyValue` is out of reach, as in
Electron without a native module, reading the registry once a second is enough.

### Manifest

Put a [`taskbar-widget.json`](examples/taskbar-widget.json) in the root of your repository,
so that managers and catalogs can show and install your widget. Its schema is in
[`schema`](schema/taskbar-widget.schema.json).

## Widgets that support it

| Widget | Author |
| --- | --- |
| [Barograph](https://github.com/Tsprnay/barograph) | Tsprnay |
| [BatTray](https://github.com/MertBak/battray) | MertBak |
| [AirPods Native](https://github.com/Gumko/airpods-native-win) | Gumko |
| [AgentMeter](https://github.com/cheapbutsimilar/Agent-Meter) | cheapbutsimilar |

To add yours, open a pull request that adds a line here.

A badge for your README:

```markdown
[![Taskbar Widgets v1](https://img.shields.io/badge/taskbar_widgets-v1-2b6cb0)](https://github.com/Tsprnay/taskbar-widgets-protocol)
```

## Repository

| Path | What |
| --- | --- |
| [`SPEC.md`](SPEC.md) | The protocol |
| [`schema`](schema) | JSON Schema of the manifest |
| [`examples`](examples) | A manifest |
| [`test-vectors`](test-vectors) | Registry contents and the layout they give |
| [`rust`](rust) | The `taskbar-widgets` crate |
| [`c`](c) | The C library and its tests |
| [`tools`](tools) | Turns the test vectors into a C header for the C tests |

## Tests

```
cd rust
cargo test
```

```
python tools/vectors_to_c.py test-vectors c/tests/vectors.h
gcc -std=c99 -Wall -o test_vectors c/tests/test_vectors.c -luser32 -ladvapi32 -lole32 -loleaut32
./test_vectors
```

With MSVC, the second command is `cl /W3 c\tests\test_vectors.c`.

## License

Copyright (c) 2026 Tsprnay. [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option. Closed-source programs can use the code too.
