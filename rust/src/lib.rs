//! Taskbar Widgets protocol v1: independent programs that live in the Windows 11 taskbar
//! share it without overlapping, in the order the user picked.
//!
//! Each widget registers with [`Widget::register`], publishes its width on each monitor
//! with [`Widget::set_width`], and on every change reads a [`Snapshot`] and moves to the
//! place the layout gives it. The first live widget on a monitor is its leader: it measures
//! the free space with a [`Measurer`] and publishes it with [`Widget::set_space`].
//!
//! The layout itself is in [`layout`] and builds on any OS.
//!
//! The protocol is described in
//! [SPEC.md](https://github.com/Tsprnay/taskbar-widgets-protocol/blob/main/SPEC.md).

pub mod layout;
#[cfg(windows)]
mod windows;

pub use layout::{Layout, Place, Slot};
#[cfg(windows)]
pub use windows::{Measure, Measurer, Snapshot, Taskbar, Widget, monitor_name};

/// Registry key of protocol v1, under `HKEY_CURRENT_USER`.
pub const ROOT: &str = r"Software\TaskbarWidgets\v1";

/// Longest widget id, in bytes.
pub const MAX_ID_LEN: usize = 64;

/// Whether `id` is a valid widget id: `author.name`, lowercase ASCII letters, digits and `-`.
pub fn is_valid_id(id: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    match id.split_once('.') {
        Some((author, name)) => id.len() <= MAX_ID_LEN && part(author) && part(name),
        None => false,
    }
}

/// Registry key name for a monitor, from its device path (or, failing that, its GDI device
/// name such as `\\.\DISPLAY1`).
pub fn monitor_key(path: &str) -> String {
    let path = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix(r"\\.\"))
        .unwrap_or(path);
    path.encode_utf16()
        .take(255)
        .map(|u| match u {
            0x5C => '#',
            0x20..=0x7E => (u as u8).to_ascii_lowercase() as char,
            _ => '_',
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        for id in ["tsprnay.barograph", "a.b", "my-name.tool-2"] {
            assert!(is_valid_id(id), "{id}");
        }
        for id in [
            "",
            "barograph",
            "Tsprnay.barograph",
            "a.b.c",
            ".b",
            "a.",
            "a b.c",
            "a_b.c",
        ] {
            assert!(!is_valid_id(id), "{id}");
        }
        assert!(is_valid_id(&format!("a.{}", "b".repeat(62))));
        assert!(!is_valid_id(&format!("a.{}", "b".repeat(63))));
    }

    #[test]
    fn monitor_keys() {
        assert_eq!(
            monitor_key(
                r"\\?\DISPLAY#DEL41A8#5&1c0f2d4b&0&UID4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
            ),
            "display#del41a8#5&1c0f2d4b&0&uid4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
        );
        assert_eq!(monitor_key(r"\\.\DISPLAY1"), "display1");
        assert_eq!(monitor_key("A\\B\u{e9}\u{1F600}"), "a#b___");
        assert_eq!(monitor_key(&"x".repeat(300)).len(), 255);
    }
}
