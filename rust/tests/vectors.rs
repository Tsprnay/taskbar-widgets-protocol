use std::fs;
use std::path::Path;

use serde_json::Value;
use taskbar_widgets::layout::{Entry, Input, Record, compute, to_physical};

fn num(v: &Value) -> Option<u32> {
    v.as_u64().map(|n| n as u32)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

fn input(registry: &Value) -> Input {
    let widgets = registry["widgets"].as_object().into_iter().flatten();
    let by_monitor = |key: &str| -> Vec<(String, u32)> {
        let values = registry[key].as_object().into_iter().flatten();
        values.map(|(m, v)| (m.clone(), num(v).unwrap())).collect()
    };
    Input {
        order: strings(&registry["order"]),
        widgets: widgets
            .map(|(id, w)| Entry {
                id: id.clone(),
                alive: w["alive"].as_bool().unwrap(),
                hidden: num(&w["hidden"]),
                monitors: w["monitors"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(m, r)| Record {
                        monitor: m.clone(),
                        want: num(&r["want"]),
                        min: num(&r["min"]),
                    })
                    .collect(),
            })
            .collect(),
        spaces: by_monitor("spaces"),
        reserved: by_monitor("reserved"),
    }
}

fn run(path: &Path) {
    let name = path.file_name().unwrap().to_string_lossy();
    let v: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let e = &v["expect"];
    let (dpi, tray) = (
        num(&v["dpi"]).unwrap(),
        v["trayLeft"].as_i64().unwrap() as i32,
    );
    let layout = compute(&input(&v["registry"]), v["monitor"].as_str().unwrap());

    assert_eq!(layout.live, strings(&e["live"]), "{name}: live");
    assert_eq!(
        layout.leader.as_deref(),
        e["leader"].as_str(),
        "{name}: leader"
    );
    assert_eq!(layout.squeezed, strings(&e["squeezed"]), "{name}: squeezed");
    match (&layout.slots, e["slots"].as_array()) {
        (None, None) => {}
        (Some(slots), Some(expected)) => {
            assert_eq!(slots.len(), expected.len(), "{name}: slot count");
            for (s, x) in slots.iter().zip(expected) {
                let (left, right) = to_physical(tray, dpi, s);
                let got = (
                    s.id.as_str(),
                    s.offset,
                    s.width,
                    i64::from(left),
                    i64::from(right),
                );
                let want = (
                    x["id"].as_str().unwrap(),
                    num(&x["offset"]).unwrap(),
                    num(&x["width"]).unwrap(),
                    x["left"].as_i64().unwrap(),
                    x["right"].as_i64().unwrap(),
                );
                assert_eq!(got, want, "{name}: slot");
            }
        }
        (got, _) => panic!("{name}: slots {got:?}, expected {}", e["slots"]),
    }
}

#[test]
fn all_vectors() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../test-vectors");
    let mut paths: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    assert!(
        paths.len() >= 15,
        "test vectors not found in {}",
        dir.display()
    );
    for p in &paths {
        run(p);
    }
}
