//! Undo, redo, unsaved changes and stored analyses of the open project.

use flowaxis_core::edit::{apply_edits, set_capacity, EditOp};
use flowaxis_core::optimize::Variable;
use flowaxis_core::sensitivity::{Factor, Parameter, SensitivityMode, SensitivityRequest};
use flowaxis_core::sizing::SizingRequest;
use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_core::*;
use flowaxis_mcp::history::ChangeKind;
use flowaxis_mcp::hub::NullSink;
use flowaxis_mcp::{Hub, Origin};
use std::sync::Arc;

fn hub() -> Arc<Hub> {
    Hub::new(build(Template::Clinic, Lang::En), Arc::new(NullSink))
}
/// Document without the results nor the dates of the studies.
fn content(h: &Hub) -> Project {
    let mut p = h.view().unwrap().project;
    p.studies = Default::default();
    for s in &mut p.scenarios {
        (s.last_result, s.result_stale) = (None, false);
    }
    p
}
fn scenario(h: &Hub, id: &str) -> Scenario {
    h.view().unwrap().project.scenarios.into_iter().find(|s| s.id == id).unwrap()
}
fn ui_edit(h: &Hub, id: &str, merge: Option<&str>, f: impl FnOnce(&mut Scenario)) {
    let mut s = scenario(h, id);
    f(&mut s);
    h.update_scenario(id, s.nodes, s.edges, s.schedules, s.notes, merge.map(Into::into)).unwrap();
}
fn short() -> RunConfig {
    RunConfig { horizon_sec: 20.0 * HOUR, warmup_sec: 0.0, replications: 3, seed: 1, ..Default::default() }
}

#[test]
fn every_kind_of_change_can_be_undone_and_redone() {
    let h = hub();
    let mut states = vec![content(&h)];
    let snap = |h: &Hub, v: &mut Vec<Project>| v.push(content(h));
    let id = h.clone_scenario("base", Some("Test".into()), Origin::Ui).unwrap();
    snap(&h, &mut states);
    ui_edit(&h, &id, None, |s| set_capacity(s, "boxes", 9).unwrap());
    snap(&h, &mut states);
    // Schedules, as edited in the resources view.
    ui_edit(&h, &id, None, |s| s.schedules[0].values[10] += 1.0);
    snap(&h, &mut states);
    let mut settings = content(&h).settings;
    settings.currency = "$".into();
    settings.calendar.start_day = 3;
    h.update_meta(ProjectMeta { name: "Renamed".into(), ..Default::default() }, settings, Origin::Ui).unwrap();
    snap(&h, &mut states);
    h.set_scenario_info(&id, Some("Other".into()), Some(true)).unwrap();
    snap(&h, &mut states);
    h.set_scenario_info(&id, None, Some(false)).unwrap();
    snap(&h, &mut states);
    h.delete_scenario(&id, Origin::Ui).unwrap();
    snap(&h, &mut states);
    assert!(h.view().unwrap().project.scenarios.iter().all(|s| s.id != id));

    for expected in states.iter().rev().skip(1) {
        assert!(h.undo().unwrap().is_some());
        let mut now = content(&h);
        now.active_scenario.clone_from(&expected.active_scenario);
        assert_eq!(&now, expected);
    }
    assert!(h.undo().unwrap().is_none());
    assert!(!h.view().unwrap().status.dirty, "back to the saved document");
    for expected in &states[1..] {
        h.redo().unwrap().unwrap();
        let mut now = content(&h);
        now.active_scenario.clone_from(&expected.active_scenario);
        assert_eq!(&now, expected);
    }
    assert!(h.redo().unwrap().is_none());
}

#[test]
fn a_deleted_scenario_returns_to_its_place_with_its_results() {
    let h = hub();
    let id = h.clone_scenario("base", None, Origin::Ui).unwrap();
    h.clone_scenario("base", None, Origin::Ui).unwrap();
    h.run_monte_carlo(&id, &short(), Origin::Ui).unwrap();
    let before = h.view().unwrap().project;
    h.delete_scenario(&id, Origin::Ui).unwrap();
    assert_eq!(h.undo().unwrap(), Some(ChangeKind::DeleteScenario));
    let after = h.view().unwrap().project;
    assert_eq!(before.scenarios, after.scenarios);
}

#[test]
fn typing_in_a_field_is_one_step() {
    let h = hub();
    let id = h.clone_scenario("base", None, Origin::Ui).unwrap();
    let start = content(&h);
    for n in 3..9 {
        ui_edit(&h, &id, Some("cap:boxes"), |s| set_capacity(s, "boxes", n).unwrap());
    }
    ui_edit(&h, &id, Some("cap:triage"), |s| set_capacity(s, "triage", 4).unwrap());
    h.undo().unwrap();
    assert_eq!(edit::capacity_of(&scenario(&h, &id), "boxes"), Some(8));
    h.undo().unwrap();
    assert_eq!(content(&h), start);
    // A new change discards what had been undone.
    ui_edit(&h, &id, None, |s| set_capacity(s, "boxes", 20).unwrap());
    assert!(h.redo().unwrap().is_none());
}

#[test]
fn rejected_changes_leave_no_trace() {
    let h = hub();
    let v = h.view().unwrap();
    assert!(h.delete_scenario("base", Origin::Ui).is_err(), "locked");
    assert!(h.update_scenario("base", vec![], vec![], vec![], vec![], None).is_err());
    assert!(h.set_scenario_info("base", Some(v.project.scenarios[1].name.clone()), None).is_err());
    let w = h.view().unwrap();
    assert_eq!((v.revision, v.status, v.project), (w.revision, w.status, w.project));
}

#[test]
fn reverting_a_remote_change_is_itself_undoable() {
    let h = hub();
    let patch = |n: u32| {
        let v = serde_json::json!([{"op": "patch_node", "id": "boxes", "patch": {"config": {"capacity": n}}}]);
        serde_json::from_value::<Vec<EditOp>>(v).unwrap()
    };
    let id = h.remote_edit(None, &patch(9)).unwrap().scenario_id;
    h.remote_edit(Some(&id), &patch(12)).unwrap();
    // Moving a block does not prevent reverting, and its position is kept.
    ui_edit(&h, &id, Some("layout"), |s| s.nodes[0].x = 777.0);
    assert_eq!(h.view().unwrap().status.mcp_undo, 2);
    h.undo_remote().unwrap();
    let s = scenario(&h, &id);
    assert_eq!((edit::capacity_of(&s, "boxes"), s.nodes[0].x), (Some(9), 777.0));
    assert_eq!(h.view().unwrap().status.mcp_undo, 1);
    assert_eq!(h.undo().unwrap(), Some(ChangeKind::RevertMcp));
    assert_eq!(edit::capacity_of(&scenario(&h, &id), "boxes"), Some(12));
    assert_eq!(h.view().unwrap().status.mcp_undo, 2);

    // An edit of the user on top would be lost: it has to be undone first.
    ui_edit(&h, &id, None, |s| set_capacity(s, "triage", 5).unwrap());
    assert!(h.undo_remote().is_err());
    h.undo().unwrap();
    h.undo_remote().unwrap();
}

#[test]
fn unsaved_changes_are_tracked() {
    let h = hub();
    let dirty = || h.view().unwrap().status.dirty;
    let id = h.clone_scenario("base", None, Origin::Ui).unwrap();
    assert!(dirty());
    h.mark_saved(h.view().unwrap().revision, "x.flowaxis".into()).unwrap();
    assert!(!dirty());
    h.select_scenario("base", Origin::Ui).unwrap();
    assert!(!dirty(), "looking at another scenario is not a change");
    ui_edit(&h, &id, None, |s| set_capacity(s, "boxes", 9).unwrap());
    h.undo().unwrap();
    assert!(!dirty());
    h.undo().unwrap();
    assert!(dirty(), "older than the saved document");
    h.redo().unwrap();
    let revision = h.view().unwrap().revision;
    ui_edit(&h, &id, None, |s| set_capacity(s, "boxes", 11).unwrap());
    h.mark_saved(revision, "x.flowaxis".into()).unwrap();
    assert!(dirty(), "edited while it was being written");
}

#[test]
fn analyses_travel_with_the_document_and_know_when_they_are_old() {
    let h = hub();
    let id = h.clone_scenario("base", None, Origin::Ui).unwrap();
    h.compare(&["base".into(), id.clone()], &short(), Origin::Ui).unwrap();
    let req = OptimizeRequest {
        variables: vec![Variable { node_id: "boxes".into(), min: 6, max: 8 }],
        max_budget: None,
        target_sla_sec: None,
        min_sla_pct: None,
        constraints: vec![],
        run: short(),
        max_evaluations: None,
    };
    h.optimize("base", &req, Origin::Ui).unwrap();
    assert!(h.view().unwrap().status.dirty);

    let text = persist::to_json(&h.view().unwrap().project).unwrap();
    let h = Hub::new(persist::from_json(&text).unwrap(), Arc::new(NullSink));
    let studies = || {
        let s = h.view().unwrap().project.studies;
        (s.comparison.unwrap(), s.optimization.unwrap())
    };
    let (c, o) = studies();
    assert!(!c.stale && !o.stale && c.at > 0);
    assert_eq!((c.result.items.len(), o.result.candidates.len()), (2, 3));

    // Only what involves the edited scenario is out of date.
    ui_edit(&h, &id, None, |s| set_capacity(s, "boxes", 9).unwrap());
    let (c, o) = studies();
    assert!(c.stale && !o.stale);
    assert!(scenario(&h, &id).result_stale && !scenario(&h, "base").result_stale);
    h.undo().unwrap();
    assert!(!studies().0.stale && !scenario(&h, &id).result_stale);
    ui_edit(&h, &id, Some("layout"), |s| s.nodes[0].x += 50.0);
    assert!(!studies().0.stale);
    // The calendar changes every result.
    let p = h.view().unwrap().project;
    let mut settings = p.settings;
    settings.calendar.start_day = 5;
    h.update_meta(p.meta, settings, Origin::Ui).unwrap();
    let (c, o) = studies();
    assert!(c.stale && o.stale && scenario(&h, "base").result_stale);
    h.undo().unwrap();
    // A deleted scenario leaves its comparison without a model.
    h.delete_scenario(&id, Origin::Ui).unwrap();
    assert!(studies().0.stale);
}

#[test]
fn edits_through_the_core_are_equivalent() {
    let h = hub();
    let ops = [EditOp::DeleteNode { id: "doctors".into() }];
    let (expected, _) = apply_edits(&scenario(&h, "base"), &ops).unwrap();
    let id = h.remote_edit(None, &ops).unwrap().scenario_id;
    assert_eq!(scenario(&h, &id).nodes, expected.nodes);
}

#[test]
fn a_shift_proposal_becomes_a_scenario() {
    let h = hub();
    let run = RunConfig { replications: 4, horizon_sec: 7.0 * 86400.0, ..RunConfig::default() };
    assert!(h.apply_sizing("x", Origin::Ui).is_err(), "there is no proposal yet");
    let req = SizingRequest { node_id: "boxes".into(), target_wait_sec: 1800.0, target_level_pct: 80.0, max_units: 12, run: run.clone(), ..SizingRequest::default() };
    let r = h.size_shifts("base", &req, Origin::Ui).unwrap();
    let id = h.apply_sizing("Turnos", Origin::Ui).unwrap();
    let sc = scenario(&h, &id);
    assert_eq!((sc.name.as_str(), sc.origin), ("Turnos", ScenarioOrigin::Optimizer));
    let used = sc.nodes.iter().find(|n| n.id == "boxes").and_then(|n| match &n.kind {
        NodeKind::Server(s) => s.schedule_id.clone(),
        NodeKind::ResourcePool(p) => p.schedule_id.clone(),
        _ => None,
    });
    let shift = sc.schedules.iter().find(|s| Some(&s.id) == used.as_ref()).expect("its own schedule");
    assert_eq!(shift.values.iter().map(|v| *v as u32).collect::<Vec<_>>(), r.units);
    h.undo().unwrap();
    assert!(h.view().unwrap().project.scenarios.iter().all(|s| s.id != id));

    let req = SensitivityRequest {
        mode: SensitivityMode::Tornado,
        parameters: vec![Parameter { factor: Factor::Arrivals, target: String::new(), low: 0.9, high: 1.1, steps: 0 }],
        run,
    };
    h.sensitivity("base", &req, Origin::Ui).unwrap();
    let text = persist::to_json(&h.view().unwrap().project).unwrap();
    let h = Hub::new(persist::from_json(&text).unwrap(), Arc::new(NullSink));
    let stale = || {
        let s = h.view().unwrap().project.studies;
        (s.sizing.unwrap().stale, s.sensitivity.unwrap().stale)
    };
    assert_eq!(stale(), (false, false));
    let mut settings = h.view().unwrap().project.settings;
    settings.calendar.start_day = 5;
    h.update_meta(h.view().unwrap().project.meta, settings, Origin::Ui).unwrap();
    assert_eq!(stale(), (true, true));
}

#[test]
fn theory_and_summary_follow_the_results() {
    let h = hub();
    let c = h.check_theory("base").unwrap();
    assert!(c.found.is_none() && !c.obstacles.is_empty(), "the clinic is not a simple queue");
    assert!(h.summary("base", Lang::Es).unwrap().is_empty());
    h.run_monte_carlo("base", &short(), Origin::Ui).unwrap();
    assert!(!h.summary("base", Lang::En).unwrap().is_empty());
}
