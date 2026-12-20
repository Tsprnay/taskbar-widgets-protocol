//! The layout algorithm of SPEC.md section 6. Pure: no Windows, no I/O.

use crate::is_valid_id;

/// Logical pixels between neighbours, and between the outer widgets and what is next to them.
pub const GAP: u32 = 4;
/// The largest `Want` a widget can have.
pub const MAX_WIDTH: u32 = 600;
/// Live widgets past this many on one monitor are left out.
pub const MAX_LIVE: usize = 64;

/// What the registry holds, as read by one widget.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    /// `Order`; empty when the value is missing.
    pub order: Vec<String>,
    pub widgets: Vec<Entry>,
    /// `Monitors\<monitor>\Space` for each monitor that has one.
    pub spaces: Vec<(String, u32)>,
    /// `Monitors\<monitor>\Reserved` for each monitor that has one.
    pub reserved: Vec<(String, u32)>,
}

/// One key under `Widgets`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    /// The process in `Pid` is running and started at `Started` (SPEC.md section 4.3).
    pub alive: bool,
    pub hidden: Option<u32>,
    pub monitors: Vec<Record>,
}

/// One key under `Widgets\<id>\Monitors`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub monitor: String,
    pub want: Option<u32>,
    pub min: Option<u32>,
}

/// Where a widget goes, in logical pixels counted from the left edge of the tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub id: String,
    /// From the tray to the widget's right edge.
    pub offset: u32,
    pub width: u32,
}

/// The layout of one monitor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Live widgets, from the tray outwards.
    pub live: Vec<String>,
    /// The widget that measures `Space`.
    pub leader: Option<String>,
    /// `None` while the monitor has no `Space`.
    pub slots: Option<Vec<Slot>>,
    /// Live widgets left out for lack of room.
    pub squeezed: Vec<String>,
}

/// What a widget should do on a monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// No `Space` yet: place the widget the way it did before the protocol.
    Unknown,
    /// Hidden by the user, squeezed out, or not registered for this monitor.
    Hidden,
    At(Slot),
}

impl Layout {
    pub fn place(&self, id: &str) -> Place {
        if !self.live.iter().any(|l| l == id) {
            return Place::Hidden;
        }
        match &self.slots {
            None => Place::Unknown,
            Some(slots) => slots
                .iter()
                .find(|s| s.id == id)
                .cloned()
                .map_or(Place::Hidden, Place::At),
        }
    }

    pub fn is_leader(&self, id: &str) -> bool {
        self.leader.as_deref() == Some(id)
    }
}

#[derive(Clone, Copy)]
struct Size<'a> {
    id: &'a str,
    want: u32,
    min: u32,
}

/// Lays out the widgets of `monitor`.
pub fn compute(input: &Input, monitor: &str) -> Layout {
    let live = live(input, monitor);
    let mut layout = Layout {
        live: live.iter().map(|s| s.id.to_string()).collect(),
        leader: live.first().map(|s| s.id.to_string()),
        ..Layout::default()
    };
    let Some(space) = input.spaces.iter().find(|(m, _)| m == monitor).map(|s| s.1) else {
        return layout;
    };
    let reserved = input
        .reserved
        .iter()
        .find(|(m, _)| m == monitor)
        .map_or(0, |r| r.1);
    let free = space.saturating_sub(reserved);
    let mut n = live.len();
    let widths = loop {
        if let Some(w) = fit(&live[..n], free) {
            break w;
        }
        n -= 1;
    };
    let mut offset = reserved.saturating_add(GAP);
    let mut slots = Vec::with_capacity(n);
    for (s, width) in live.iter().zip(widths) {
        slots.push(Slot {
            id: s.id.to_string(),
            offset,
            width,
        });
        offset += width + GAP;
    }
    layout.slots = Some(slots);
    layout.squeezed = live[n..].iter().map(|s| s.id.to_string()).collect();
    layout
}

fn live<'a>(input: &'a Input, monitor: &str) -> Vec<Size<'a>> {
    let size = |e: &'a Entry| -> Option<Size<'a>> {
        if !e.alive || e.hidden == Some(1) || !is_valid_id(&e.id) {
            return None;
        }
        let r = e.monitors.iter().find(|r| r.monitor == monitor)?;
        let want = r.want?.min(MAX_WIDTH);
        if want == 0 {
            return None;
        }
        let min = r.min.unwrap_or(want).clamp(1, want);
        Some(Size {
            id: &e.id,
            want,
            min,
        })
    };
    let entry = |id: &str| input.widgets.iter().find(|e| e.id == id);

    let mut out: Vec<Size> = Vec::new();
    for (i, id) in input.order.iter().enumerate() {
        if input.order[..i].contains(id) {
            continue;
        }
        if let Some(s) = entry(id).and_then(size) {
            out.push(s);
        }
    }
    let mut rest: Vec<Size> = input
        .widgets
        .iter()
        .filter(|e| !input.order.contains(&e.id))
        .filter_map(size)
        .collect();
    rest.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
    rest.dedup_by(|a, b| a.id == b.id);
    out.extend(rest);
    out.truncate(MAX_LIVE);
    out
}

/// Widths for all of `sizes`, or `None` if even their `Min` does not fit.
fn fit(sizes: &[Size], space: u32) -> Option<Vec<u32>> {
    if sizes.is_empty() {
        return Some(Vec::new());
    }
    let gaps = u64::from(GAP) * (sizes.len() as u64 + 1);
    let avail = u64::from(space).checked_sub(gaps)?;
    let want: u64 = sizes.iter().map(|s| u64::from(s.want)).sum();
    if want <= avail {
        return Some(sizes.iter().map(|s| s.want).collect());
    }
    let min: u64 = sizes.iter().map(|s| u64::from(s.min)).sum();
    if min > avail {
        return None;
    }
    let deficit = want - avail;
    let flex = want - min;
    let mut cuts: Vec<u64> = sizes
        .iter()
        .map(|s| deficit * u64::from(s.want - s.min) / flex)
        .collect();
    let mut rest = deficit - cuts.iter().sum::<u64>();
    for (s, cut) in sizes.iter().zip(cuts.iter_mut()).rev() {
        if rest == 0 {
            break;
        }
        if u64::from(s.want - s.min) > *cut {
            *cut += 1;
            rest -= 1;
        }
    }
    Some(
        sizes
            .iter()
            .zip(cuts)
            .map(|(s, cut)| s.want - cut as u32)
            .collect(),
    )
}

/// Physical left and right edges of `slot`. `tray_left` is the left edge of the tray in
/// physical pixels; `dpi` is the monitor's (96 at 100 %).
pub fn to_physical(tray_left: i32, dpi: u32, slot: &Slot) -> (i32, i32) {
    let dpi = if dpi == 0 { 96 } else { dpi };
    let px = |d: u32| ((u64::from(d) * u64::from(dpi) + 48) / 96) as i64;
    let tray = i64::from(tray_left);
    let left = tray - px(slot.offset + slot.width);
    let right = tray - px(slot.offset);
    (left as i32, right as i32)
}

/// Physical pixels to logical ones, rounded down.
pub fn to_logical(physical: i32, dpi: u32) -> u32 {
    let dpi = if dpi == 0 { 96 } else { dpi };
    (i64::from(physical.max(0)) * 96 / i64::from(dpi)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(id: &str, want: u32, min: u32) -> Entry {
        Entry {
            id: id.into(),
            alive: true,
            hidden: None,
            monitors: vec![Record {
                monitor: "m".into(),
                want: Some(want),
                min: Some(min),
            }],
        }
    }

    fn widths(space: u32, sizes: &[(u32, u32)]) -> Vec<u32> {
        let widgets: Vec<Entry> = sizes
            .iter()
            .enumerate()
            .map(|(i, s)| widget(&format!("a.w{i}"), s.0, s.1))
            .collect();
        let input = Input {
            order: Vec::new(),
            widgets,
            spaces: vec![("m".into(), space)],
            reserved: Vec::new(),
        };
        compute(&input, "m")
            .slots
            .unwrap()
            .iter()
            .map(|s| s.width)
            .collect()
    }

    #[test]
    fn leftover_pixels_come_from_the_far_end() {
        // Deficit 5 over flex 20 + 20 + 20: 1 each, then 2 more from the end.
        assert_eq!(
            widths(16 + 85, &[(30, 10), (30, 10), (30, 10)]),
            [29, 28, 28]
        );
    }

    #[test]
    fn widget_at_min_gives_nothing() {
        assert_eq!(widths(12 + 61, &[(40, 40), (30, 20)]), [40, 21]);
    }

    #[test]
    fn edges_meet() {
        let a = Slot {
            id: "a.a".into(),
            offset: 4,
            width: 33,
        };
        let b = Slot {
            id: "b.b".into(),
            offset: 37,
            width: 10,
        };
        for dpi in [96, 120, 144, 168, 192, 241] {
            assert_eq!(to_physical(1000, dpi, &a).0, to_physical(1000, dpi, &b).1);
        }
    }
}
