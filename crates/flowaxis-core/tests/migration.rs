//! Documents written by version 0.1.0 always open.

use flowaxis_core::monte_carlo::run_monte_carlo;
use flowaxis_core::persist::{format_of, from_json, to_json};
use flowaxis_core::*;
use serde_json::Value;

const FILES: [(&str, &str); 6] = [
    ("blank", include_str!("fixtures/v1/blank.flowaxis")),
    ("clinic", include_str!("fixtures/v1/clinic.flowaxis")),
    ("factory", include_str!("fixtures/v1/factory.flowaxis")),
    ("features", include_str!("fixtures/v1/features.flowaxis")),
    ("supermarket", include_str!("fixtures/v1/supermarket.flowaxis")),
    ("warehouse", include_str!("fixtures/v1/warehouse.flowaxis")),
];

/// Every value of `old` is still in `new`; new fields are allowed.
fn contains(new: &Value, old: &Value, path: &str) {
    match (new, old) {
        (Value::Object(n), Value::Object(o)) => {
            for (k, v) in o {
                if ["schema_version", "result_stale", "last_result"].contains(&k.as_str()) {
                    continue;
                }
                contains(n.get(k).unwrap_or(&Value::Null), v, &format!("{path}.{k}"));
            }
        }
        (Value::Array(n), Value::Array(o)) => {
            assert_eq!(n.len(), o.len(), "{path}");
            for (i, (a, b)) in n.iter().zip(o).enumerate() {
                contains(a, b, &format!("{path}[{i}]"));
            }
        }
        _ => assert_eq!(new, old, "{path}"),
    }
}

#[test]
fn nothing_is_lost_from_format_one() {
    for (name, text) in FILES {
        assert_eq!(format_of(text), Some(1), "{name}");
        let p = from_json(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(p.schema_version, SCHEMA_VERSION);
        let written = to_json(&p).unwrap();
        assert_eq!(format_of(&written), Some(2));
        contains(&serde_json::from_str(&written).unwrap(), &serde_json::from_str(text).unwrap(), name);
        assert_eq!(from_json(&written).unwrap(), p, "{name}: stable after migrating");
    }
}

#[test]
fn migrated_models_still_simulate() {
    let cfg = RunConfig { horizon_sec: 48.0 * HOUR, warmup_sec: 0.0, replications: 3, seed: 7, ..Default::default() };
    let mut results = 0;
    for (name, text) in FILES {
        let p = from_json(text).unwrap();
        for s in &p.scenarios {
            // The random streams changed: the old numbers cannot be repeated.
            assert_eq!(s.result_stale, s.last_result.is_some());
            results += usize::from(s.last_result.is_some());
            if s.nodes.is_empty() {
                continue;
            }
            let errors: Vec<_> = validate(s).into_iter().filter(|i| i.severity == Severity::Error).collect();
            assert!(errors.is_empty(), "{name}: {errors:?}");
            let r = run_monte_carlo(s, &p.settings.calendar, &cfg, &Control::default()).unwrap();
            assert!(r.kpi("throughput_per_hour").unwrap() > 0.0, "{name}/{}", s.name);
        }
    }
    assert!(results >= 2, "the files include results of version 0.1.0");
}

#[test]
fn damaged_files_are_rejected_with_a_reason() {
    let (_, good) = FILES[1];
    for text in ["", "{", "null", "[]", "{}", "{\"schema_version\": 0}", "{\"schema_version\": \"1\"}", "PK\u{3}\u{4}"] {
        assert!(from_json(text).unwrap_err().contains("not a valid FlowAxis document"), "{text}");
    }
    assert!(from_json(&good.replacen("\"schema_version\": 1", "\"schema_version\": 99", 1)).unwrap_err().contains("99"));
    // Any truncation of the file is an error, never a crash.
    for cut in (0..good.len()).step_by(good.len() / 300) {
        if good.is_char_boundary(cut) {
            assert!(from_json(&good[..cut]).is_err());
        }
    }
    let mut v: Value = serde_json::from_str(good).unwrap();
    v["scenarios"][1]["id"] = v["scenarios"][0]["id"].clone();
    assert!(from_json(&v.to_string()).unwrap_err().contains("identifier"));
    let mut v: Value = serde_json::from_str(good).unwrap();
    v["scenarios"][0]["edges"][0]["to"] = "nowhere".into();
    assert!(from_json(&v.to_string()).is_err());
    let mut v: Value = serde_json::from_str(good).unwrap();
    v["active_scenario"] = "gone".into();
    assert_eq!(from_json(&v.to_string()).unwrap().active_scenario, "base");
    // Text editors may add a byte-order mark.
    assert!(from_json(&format!("\u{feff}{good}")).is_ok());
}
