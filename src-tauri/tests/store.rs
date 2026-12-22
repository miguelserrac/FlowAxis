//! Local store tests. The module is compiled on its own so that this binary does
//! not depend on the desktop runtime and also runs on headless Windows machines.

#[allow(dead_code)]
#[path = "../src/store.rs"]
mod store;

use std::path::PathBuf;
use store::*;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flowaxis-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn preferences_persist_and_are_sanitised() {
    let dir = temp("prefs");
    let s = Store::open(dir.clone()).unwrap();
    assert_eq!(s.preferences(), Preferences::default());
    let p = Preferences { lang: "xx".into(), mcp_port: 80, left_width: 9_000, theme: "light".into(), ..Default::default() }.sanitized();
    assert_eq!((p.lang.as_str(), p.mcp_port, p.left_width), ("es", 7420, 420));
    s.set_preferences(&p).unwrap();
    drop(s);
    assert_eq!(Store::open(dir.clone()).unwrap().preferences(), p);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn history_is_bounded_and_recent_first() {
    let dir = temp("history");
    let s = Store::open(dir.clone()).unwrap();
    for i in 0..HISTORY_LIMIT + 20 {
        let e = HistoryEntry {
            at: 0,
            project: "p".into(),
            scenario: format!("s{i}"),
            replications: 1,
            horizon_sec: 1.0,
            seed: 1,
            wait_p95: None,
            throughput_per_hour: Some(2.0),
            sla_pct: None,
            total_cost_per_hour: None,
        };
        s.add_history(&e).unwrap();
    }
    let h = s.history(10_000).unwrap();
    assert_eq!((h.len() as u32, h[0].scenario.as_str()), (HISTORY_LIMIT, "s519"));
    assert!(h[0].at > 1_600_000_000);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn files_are_replaced_atomically() {
    let dir = temp("files");
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("a.flowaxis");
    write_atomic(&f, "one").unwrap();
    write_atomic(&f, "two").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "two");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}
