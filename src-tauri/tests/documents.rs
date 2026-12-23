//! Opening, saving, recovering and versioning documents, without the desktop
//! runtime (see `store.rs`).

#[allow(dead_code)]
#[path = "../src/exchange.rs"]
mod exchange;
#[allow(dead_code)]
#[path = "../src/library.rs"]
mod library;
#[allow(dead_code)]
#[path = "../src/session.rs"]
mod session;
#[allow(dead_code)]
#[path = "../src/store.rs"]
mod store;

use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_core::{persist, Project, RunConfig};
use flowaxis_mcp::hub::{NullSink, NO_PROJECT};
use flowaxis_mcp::{Hub, Origin};
use library::*;
use session::Session;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use store::Store;

struct Desk {
    dir: PathBuf,
    store: Arc<Store>,
    session: Session,
    hub: Arc<Hub>,
}

impl Desk {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("flowaxis-doc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("files")).unwrap();
        Self::start(dir)
    }
    /// A new execution of the application on the same data.
    fn start(dir: PathBuf) -> Self {
        let store = Arc::new(Store::open(dir.join("data")).unwrap());
        let hub = Hub::new(build(Template::Blank, Lang::En), Arc::new(NullSink));
        hub.close().unwrap();
        Desk { session: Session::new(store.clone()), dir, store, hub }
    }
    fn file(&self, name: &str) -> PathBuf {
        self.dir.join("files").join(name)
    }
    fn template(&self, t: Template) {
        self.session.open(&self.hub, build(t, Lang::En), None).unwrap();
    }
    fn project(&self) -> Project {
        self.hub.view().unwrap().project
    }
    fn rename_variant(&self, name: &str) {
        self.hub.set_scenario_info("variant-1", Some(name.into()), None).unwrap();
    }
    fn variant(&self) -> String {
        self.project().scenarios[1].name.clone()
    }
    fn dirty(&self) -> bool {
        self.hub.view().unwrap().status.dirty
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(self.dir.join("files"));
        }
    }
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

#[test]
fn nothing_works_until_a_project_is_open() {
    let d = Desk::new("closed");
    assert!(!d.hub.view().unwrap().open);
    assert_eq!(d.hub.undo().unwrap_err(), NO_PROJECT);
    assert_eq!(d.hub.clone_scenario("base", None, Origin::Mcp).unwrap_err(), NO_PROJECT);
    d.session.keep(&d.hub).unwrap();
    assert!(d.store.recoveries().unwrap().is_empty());

    d.template(Template::Factory);
    assert!(d.hub.view().unwrap().open);
    d.hub.clone_scenario("base", None, Origin::Ui).unwrap();
    d.session.close(&d.hub).unwrap();
    assert!(!d.hub.view().unwrap().open && d.hub.read().is_err());
}

#[test]
fn unsaved_work_is_recovered_after_a_crash() {
    let d = Desk::new("crash");
    d.template(Template::Clinic);
    d.session.keep(&d.hub).unwrap();
    assert!(d.store.recoveries().unwrap().is_empty(), "nothing to recover from an untouched template");
    d.rename_variant("Work in progress");
    d.session.keep(&d.hub).unwrap();

    // The application ends without closing the project.
    let again = Desk::start(d.dir.clone());
    let found = again.store.recoveries().unwrap();
    assert_eq!((found.len(), found[0].path.as_ref()), (1, None));
    assert!(!found[0].thumb.nodes.is_empty());
    again.session.recover(&again.hub, &found[0].key).unwrap();
    assert_eq!(again.variant(), "Work in progress");
    assert!(again.dirty(), "recovered work is still unsaved");
    again.session.keep(&again.hub).unwrap();
    assert_eq!(again.store.recoveries().unwrap().len(), 1, "the same copy is reused");

    // Saving makes the copy unnecessary.
    let f = again.file("clinic.flowaxis");
    again.session.save(&again.hub, &f).unwrap();
    assert!(!again.dirty() && again.store.recoveries().unwrap().is_empty());
    assert_eq!(read_document(&f).unwrap().scenarios[1].name, "Work in progress");
    assert_eq!(again.session.last(), Some(f));
}

#[test]
fn each_document_has_its_own_recovery_copy() {
    let d = Desk::new("copies");
    let (a, b) = (d.file("a.flowaxis"), d.file("b.flowaxis"));
    for (f, t) in [(&a, Template::Clinic), (&b, Template::Factory)] {
        d.template(t);
        d.session.save(&d.hub, f).unwrap();
    }
    d.session.open_file(&d.hub, &a).unwrap();
    d.rename_variant("Changed A");
    d.session.keep(&d.hub).unwrap();
    // A crash, and then another file with changes and another crash.
    let d2 = Desk::start(d.dir.clone());
    d2.session.open_file(&d2.hub, &b).unwrap();
    d2.rename_variant("Changed B");
    d2.session.keep(&d2.hub).unwrap();
    let d3 = Desk::start(d.dir.clone());
    let keys: Vec<_> = d3.store.recoveries().unwrap().into_iter().map(|r| r.path.unwrap()).collect();
    assert_eq!(keys.len(), 2);
    assert!(keys.contains(&shown(&a)) && keys.contains(&shown(&b)));

    // Opening the file does not lose the copy until it is discarded.
    d3.session.open_file(&d3.hub, &a).unwrap();
    d3.session.keep(&d3.hub).unwrap();
    assert_ne!(d3.variant(), "Changed A");
    let (p, _) = d3.store.read_recovery(&recovery_key(&shown(&a))).unwrap();
    assert_eq!(p.scenarios[1].name, "Changed A");

    // Giving up the changes removes only the copy of the open document.
    d3.session.recover(&d3.hub, &recovery_key(&shown(&b))).unwrap();
    assert_eq!(d3.variant(), "Changed B");
    d3.session.close(&d3.hub).unwrap();
    let left = d3.store.recoveries().unwrap();
    assert_eq!((left.len(), left[0].path.clone()), (1, Some(shown(&a))));

    // Undoing everything leaves nothing to recover.
    d3.session.open_file(&d3.hub, &b).unwrap();
    d3.rename_variant("Twice");
    d3.session.keep(&d3.hub).unwrap();
    assert_eq!(d3.store.recoveries().unwrap().len(), 2);
    d3.hub.undo().unwrap();
    d3.session.keep(&d3.hub).unwrap();
    assert_eq!(d3.store.recoveries().unwrap().len(), 1);
}

#[test]
fn old_documents_are_kept_before_replacing_them() {
    let d = Desk::new("v1");
    let original = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../crates/flowaxis-core/tests/fixtures/v1/clinic.flowaxis")).unwrap();
    assert_eq!(persist::format_of(&original), Some(1));
    let f = d.file("old.flowaxis");
    std::fs::write(&f, &original).unwrap();
    d.session.open_file(&d.hub, &f).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), original, "opening does not modify the file");
    assert!(!d.dirty());

    d.rename_variant("New name");
    d.session.save(&d.hub, &f).unwrap();
    let copy = d.file("old.flowaxis.v1.bak");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), original);
    assert_eq!(persist::format_of(&std::fs::read_to_string(&f).unwrap()), Some(2));

    // Saving again does not touch the copy, and another old file with the same
    // name gets its own.
    d.session.save(&d.hub, &f).unwrap();
    assert_eq!(std::fs::read_dir(d.dir.join("files")).unwrap().count(), 2);
    let other = original.replacen("\"seed\"", " \"seed\"", 1);
    std::fs::write(&f, &other).unwrap();
    assert!(keep_old_format(&f).unwrap().is_some());
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), original);
    assert_eq!(std::fs::read_to_string(d.file("old.flowaxis.v1-2.bak")).unwrap(), other);
}

#[test]
fn versions_can_be_compared_and_restored() {
    let d = Desk::new("versions");
    let f = d.file("v.flowaxis");
    let path = shown(&f);
    d.template(Template::Clinic);
    d.session.save(&d.hub, &f).unwrap();
    d.session.save(&d.hub, &f).unwrap();
    assert_eq!(d.store.versions(&path).unwrap().len(), 1, "identical versions are stored once");
    d.store.add_version(&path, "before the change", &d.project()).unwrap();
    let v = d.store.versions(&path).unwrap();
    assert_eq!((v.len(), v[0].note.as_str()), (1, "before the change"));

    let run = RunConfig { replications: 2, horizon_sec: 7200.0, warmup_sec: 0.0, ..Default::default() };
    d.hub.run_monte_carlo("base", &run, Origin::Ui).unwrap();
    d.hub.delete_scenario("variant-1", Origin::Ui).unwrap();
    d.hub.clone_scenario("base", Some("Other".into()), Origin::Ui).unwrap();
    d.session.save(&d.hub, &f).unwrap();
    assert!(d.store.versions(&path).unwrap().iter().all(|v| v.bytes < 200_000), "results are not stored");

    let old = d.store.read_version(&path, v[0].id).unwrap();
    let changes = compare_versions(&old, &d.project());
    let states: Vec<_> = changes.iter().map(|c| c.state).collect();
    // The new scenario took the free identifier of the deleted one.
    assert_eq!(states, ["same", "changed"]);

    d.hub.restore(old).unwrap();
    assert_eq!(d.variant(), "Extra doctor");
    assert!(d.dirty());
    assert!(d.project().scenarios[0].last_result.is_some(), "results of an identical model are kept");
    d.hub.undo().unwrap();
    assert_eq!(d.variant(), "Other");
    assert!(!d.dirty());

    d.store.delete_version(&path, v[0].id).unwrap();
    assert!(d.store.read_version(&path, v[0].id).is_err());
}

#[test]
fn the_history_of_versions_is_bounded() {
    let d = Desk::new("bounded");
    let mut p = build(Template::Blank, Lang::En);
    d.store.add_version("x", "keep me", &p).unwrap();
    for i in 0..MAX_VERSIONS + 15 {
        p.meta.description = format!("version {i}");
        d.store.add_version("x", "", &p).unwrap();
    }
    let v = d.store.versions("x").unwrap();
    assert_eq!(v.len() as u32, MAX_VERSIONS + 1);
    assert!(v.iter().any(|v| v.note == "keep me"));
    // Large documents are limited by size.
    p.meta.description = "z".repeat(5_000_000);
    for i in 0..14 {
        p.meta.author = i.to_string();
        d.store.add_version("big", "", &p).unwrap();
    }
    let total: u64 = d.store.versions("big").unwrap().iter().chain(&d.store.versions("x").unwrap()).map(|v| v.bytes).sum();
    assert!(total <= MAX_VERSION_BYTES, "{total}");
    assert!(d.store.versions("x").unwrap().iter().any(|v| v.note == "keep me"));
}

#[test]
fn recent_files_survive_being_moved() {
    let d = Desk::new("recents");
    let (a, b) = (d.file("a.flowaxis"), d.file("b.flowaxis"));
    for f in [&a, &b] {
        d.template(Template::Warehouse);
        d.session.save(&d.hub, f).unwrap();
    }
    let paths = |d: &Desk| d.store.recents().unwrap().into_iter().map(|r| (r.path, r.exists)).collect::<Vec<_>>();
    assert_eq!(paths(&d), [(shown(&b), true), (shown(&a), true)]);
    d.store.pin_recent(&shown(&a), true).unwrap();
    std::fs::remove_file(&b).unwrap();
    assert_eq!(paths(&d), [(shown(&a), true), (shown(&b), false)]);
    assert!(d.session.open_file(&d.hub, &b).is_err());
    assert_eq!(d.hub.view().unwrap().path, Some(shown(&b)), "a failure keeps the open project");

    let copy = d.store.duplicate_file(&shown(&a), "copy").unwrap();
    assert!(copy.ends_with("a - copy.flowaxis") && Path::new(&copy).is_file());
    assert!(d.store.duplicate_file(&shown(&a), "copy").unwrap().ends_with("a - copy 2.flowaxis"));
    assert!(d.store.is_recent(&copy));
    d.store.forget_recent(&copy).unwrap();
    assert!(!d.store.is_recent(&copy) && Path::new(&copy).is_file(), "forgetting never deletes files");
}

#[test]
fn own_templates_are_managed_by_identifier() {
    let d = Desk::new("templates");
    d.template(Template::Factory);
    d.hub.run_monte_carlo("base", &RunConfig { replications: 2, horizon_sec: 3600.0, warmup_sec: 0.0, ..Default::default() }, Origin::Ui).unwrap();
    let id = d.store.save_template("  My line ", "Two machines", &d.project()).unwrap();
    d.store.save_template("Another", "", &d.project()).unwrap();
    let list = d.store.own_templates();
    assert_eq!(list.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Another", "My line"]);
    let p = read_document(&d.store.template_file(&id).unwrap()).unwrap();
    assert!(p.scenarios.iter().all(|s| s.last_result.is_none()));
    d.store.rename_template(&id, "Line 2", "").unwrap();
    assert!(d.store.own_templates().iter().any(|t| t.name == "Line 2" && t.description.is_empty()));
    for bad in ["../data/flowaxis", "..", "", "/etc/passwd"] {
        assert!(d.store.template_file(bad).is_err() && d.store.delete_template(bad).is_err());
    }
    d.store.delete_template(&id).unwrap();
    assert_eq!(d.store.own_templates().len(), 1);
}

#[test]
fn the_session_of_the_first_version_is_adopted() {
    let d = Desk::new("adopt");
    let text = persist::to_json(&build(Template::Supermarket, Lang::En)).unwrap();
    std::fs::write(d.dir.join("data/session.flowaxis"), &text).unwrap();
    d.store.set("session", &serde_json::json!({ "path": null, "dirty": true })).unwrap();
    d.store.adopt_old_session().unwrap();
    let r = d.store.recoveries().unwrap();
    assert_eq!((r.len(), r[0].name.as_str()), (1, "Supermarket tills"));
    d.store.adopt_old_session().unwrap();
    assert_eq!(d.store.recoveries().unwrap().len(), 1, "only once");
}

#[test]
fn damaged_files_are_rejected_with_a_reason() {
    let d = Desk::new("damaged");
    for (name, text) in [("empty", ""), ("cut", "{\"schema_version\": 2, \"meta\""), ("other", "{\"a\": 1}"), ("future", "{\"schema_version\": 99}")] {
        let f = d.file(&format!("{name}.flowaxis"));
        std::fs::write(&f, text).unwrap();
        let e = d.session.open_file(&d.hub, &f).unwrap_err();
        assert!(e.contains(name) && e.len() > 20, "{e}");
        assert!(!d.hub.view().unwrap().open);
    }
}

#[test]
fn scenarios_of_another_document_arrive_as_one_change() {
    let d = Desk::new("import_scenarios");
    d.session.open(&d.hub, build(Template::Clinic, Lang::Es), None).unwrap();
    let mut other = build(Template::Factory, Lang::Es);
    let run = RunConfig { replications: 2, horizon_sec: 86_400.0, ..other.settings.run.clone() };
    let r = flowaxis_core::run_monte_carlo(&other.scenarios[0], &other.settings.calendar, &run, &Default::default()).unwrap();
    other.scenarios[0].last_result = Some(Box::new(r));
    let file = d.dir.join("other.flowaxis");
    std::fs::write(&file, persist::to_json(&other).unwrap()).unwrap();

    let x = exchange::Exchange::default();
    let offers = x.load_scenarios(&file).unwrap();
    assert_eq!((offers.len(), offers[0].simulated, offers[1].simulated), (2, true, false));
    let before = d.hub.view().unwrap().project;
    assert!(x.import_scenarios(&d.hub, &[]).is_err());
    let ids: Vec<String> = offers.iter().map(|o| o.id.clone()).collect();
    assert_eq!(x.import_scenarios(&d.hub, &ids).unwrap(), 2);
    let p = d.hub.view().unwrap().project;
    assert_eq!(p.scenarios.len(), before.scenarios.len() + 2);
    let new = &p.scenarios[before.scenarios.len()];
    assert!(new.last_result.is_some() && !new.result_stale && !new.locked && new.name == "Base 2");
    // The file was released, and everything goes away in one step.
    assert!(x.import_scenarios(&d.hub, &ids).is_err());
    d.hub.undo().unwrap();
    assert_eq!(d.hub.view().unwrap().project, before);
}

#[test]
fn tables_are_split_again_and_read_by_columns() {
    use exchange::*;
    let d = Desk::new("import_csv");
    let file = d.dir.join("tiempos.csv");
    std::fs::write(&file, "paciente;min\nA;3,5\nB;x\nC;4\n").unwrap();
    let x = Exchange::default();
    assert!(x.split_csv(',').is_err());
    let p = x.load_csv(&file).unwrap();
    assert_eq!((p.delimiter, p.decimal, p.columns, p.total, p.name.as_str()), (';', ',', 2, 3, "tiempos.csv"));
    let Reading::Samples(s) = x.read_csv(&ReadRequest::Samples { column: 1, unit: flowaxis_core::TimeUnit::Minutes }).unwrap() else { panic!() };
    assert_eq!((s.values, s.issues.total, s.issues.list[0].line), (vec![210.0, 240.0], 1, 3));
    assert_eq!(x.split_csv('\t').unwrap().columns, 1);
    x.forget().unwrap();
    assert!(x.split_csv(';').is_err());
}
