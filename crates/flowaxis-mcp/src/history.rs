//! Undo and redo for the whole project.
//!
//! An entry keeps what a change replaced: the previous content of the affected
//! scenarios, the settings or a deleted scenario. Applying an entry swaps that
//! content with the current one and returns the opposite entry, so the same
//! code goes backwards and forwards. Results are never part of the history.

use crate::hub::Origin;
use flowaxis_core::{Project, ProjectMeta, ProjectSettings, Scenario};
use serde::Serialize;
use std::time::{Duration, Instant};

const LIMIT: usize = 200;
/// Pause that separates two consecutive edits of the same field.
const MERGE: Duration = Duration::from_millis(1500);
/// Name under which changes of the project settings are tracked.
const SETTINGS: &str = "\u{0}settings";

/// What a change did, to describe it in the menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Model,
    Layout,
    Settings,
    CreateScenario,
    DeleteScenario,
    ScenarioInfo,
    Mcp,
    RevertMcp,
    /// An earlier version of the document was brought back.
    Restore,
}

struct Slot {
    index: usize,
    id: String,
    /// Content to restore; `None` when the scenario did not exist.
    content: Option<Box<Scenario>>,
}

pub struct Entry {
    serial: u64,
    pub kind: ChangeKind,
    origin: Origin,
    merge: Option<(String, Instant)>,
    meta: Option<ProjectMeta>,
    settings: Option<ProjectSettings>,
    slots: Vec<Slot>,
    active: String,
    /// Identity of the content that this entry restores.
    content: u64,
    /// Scenarios whose behaviour changed; positions and names do not count.
    behaviour: Vec<String>,
    /// Remote change cancelled by this one.
    reverts: Option<u64>,
}

/// Same content, ignoring results.
fn same(a: &Scenario, b: &Scenario) -> bool {
    a.name == b.name && a.locked == b.locked && a.origin == b.origin && a.nodes == b.nodes && a.edges == b.edges && a.schedules == b.schedules && a.notes == b.notes
}

impl Entry {
    /// Compares two states; `None` when nothing worth undoing changed.
    fn between(before: &Project, after: &Project) -> Option<Entry> {
        let mut slots = Vec::new();
        let mut behaviour = Vec::new();
        for (index, b) in before.scenarios.iter().enumerate() {
            let now = after.scenarios.iter().find(|a| a.id == b.id);
            if now.is_none_or(|a| !same(a, b)) {
                if now.is_none_or(|a| !a.same_dynamics(b)) {
                    behaviour.push(b.id.clone());
                }
                slots.push(Slot { index, id: b.id.clone(), content: Some(Box::new(b.clone())) });
            }
        }
        for (index, a) in after.scenarios.iter().enumerate() {
            if !before.scenarios.iter().any(|b| b.id == a.id) {
                behaviour.push(a.id.clone());
                slots.push(Slot { index, id: a.id.clone(), content: None });
            }
        }
        let meta = (before.meta != after.meta).then(|| before.meta.clone());
        let settings = (before.settings != after.settings).then(|| before.settings.clone());
        if meta.is_some() || settings.is_some() {
            behaviour.push(SETTINGS.into());
        } else if slots.is_empty() {
            return None;
        }
        Some(Entry {
            serial: 0,
            kind: ChangeKind::Model,
            origin: Origin::Ui,
            merge: None,
            meta,
            settings,
            slots,
            active: before.active_scenario.clone(),
            content: 0,
            behaviour,
            reverts: None,
        })
    }

    /// Exchanges the stored content with the current one.
    fn swap(&mut self, p: &mut Project, content: &mut u64) {
        if let Some(m) = &mut self.meta {
            std::mem::swap(m, &mut p.meta);
            // The dates belong to the file, not to its content.
            (p.meta.created, p.meta.modified) = (m.created, m.modified);
        }
        if let Some(s) = &mut self.settings {
            std::mem::swap(s, &mut p.settings);
        }
        for slot in &mut self.slots {
            let at = p.scenarios.iter().position(|s| s.id == slot.id);
            match (at, slot.content.take()) {
                (Some(i), Some(mut old)) => {
                    old.last_result = p.scenarios[i].last_result.take();
                    std::mem::swap(old.as_mut(), &mut p.scenarios[i]);
                    slot.content = Some(old);
                }
                (Some(i), None) => {
                    slot.index = i;
                    slot.content = Some(Box::new(p.scenarios.remove(i)));
                }
                (None, Some(old)) => p.scenarios.insert(slot.index.min(p.scenarios.len()), *old),
                (None, None) => {}
            }
        }
        std::mem::swap(&mut self.active, &mut p.active_scenario);
        std::mem::swap(&mut self.content, content);
        ensure_active(p);
        self.merge = None;
    }
}

fn ensure_active(p: &mut Project) {
    if !p.scenarios.iter().any(|s| s.id == p.active_scenario) {
        p.active_scenario = p.scenarios.first().map(|s| s.id.clone()).unwrap_or_default();
    }
}

#[derive(Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    serial: u64,
    /// Identity of the current content, restored by undo and redo.
    content: u64,
}

impl History {
    pub fn content(&self) -> u64 {
        self.content
    }
    pub fn undo_kind(&self) -> Option<ChangeKind> {
        self.undo.last().map(|e| e.kind)
    }
    pub fn redo_kind(&self) -> Option<ChangeKind> {
        self.redo.last().map(|e| e.kind)
    }

    /// Records a change. Consecutive ones with the same `merge` are one step.
    pub fn record(&mut self, before: &Project, after: &Project, kind: ChangeKind, origin: Origin, merge: Option<String>) {
        let Some(mut e) = Entry::between(before, after) else { return };
        self.serial += 1;
        self.redo.clear();
        (e.serial, e.kind, e.origin, e.content) = (self.serial, kind, origin, self.content);
        e.merge = merge.map(|m| (m, Instant::now()));
        self.content = self.serial;
        if let (Some((key, now)), Some(last)) = (&e.merge, self.undo.last_mut()) {
            let slots = |e: &Entry| e.slots.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
            if last.merge.as_ref().is_some_and(|m| m.0 == *key && now.duration_since(m.1) < MERGE)
                && slots(last) == slots(&e)
                && (last.meta.is_some(), last.settings.is_some()) == (e.meta.is_some(), e.settings.is_some())
            {
                last.merge = e.merge;
                for b in e.behaviour {
                    if !last.behaviour.contains(&b) {
                        last.behaviour.push(b);
                    }
                }
                return;
            }
        }
        self.undo.push(e);
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
    }

    fn travel(from: &mut Vec<Entry>, to: &mut Vec<Entry>, content: &mut u64, p: &mut Project) -> Option<ChangeKind> {
        let mut e = from.pop()?;
        e.swap(p, content);
        let kind = e.kind;
        to.push(e);
        Some(kind)
    }
    pub fn undo(&mut self, p: &mut Project) -> Option<ChangeKind> {
        Self::travel(&mut self.undo, &mut self.redo, &mut self.content, p)
    }
    pub fn redo(&mut self, p: &mut Project) -> Option<ChangeKind> {
        Self::travel(&mut self.redo, &mut self.undo, &mut self.content, p)
    }

    /// Remote changes that can be reverted on their own, latest first: those
    /// without later edits of the user on the same scenario.
    fn revertible(&self) -> Vec<usize> {
        let mut blocked: Vec<&String> = Vec::new();
        let mut reverted: Vec<u64> = Vec::new();
        let mut out = Vec::new();
        for (i, e) in self.undo.iter().enumerate().rev() {
            if let Some(s) = e.reverts {
                reverted.push(s);
            } else if e.origin == Origin::Ui {
                blocked.extend(&e.behaviour);
            } else if !reverted.contains(&e.serial) && !e.behaviour.iter().any(|b| blocked.contains(&b)) {
                out.push(i);
            }
        }
        out
    }
    pub fn remote_count(&self) -> usize {
        self.revertible().len()
    }

    /// Reverts the latest remote change as a new, undoable change. Positions,
    /// names and locks set by the user afterwards are kept.
    pub fn revert_remote(&mut self, p: &mut Project) -> Result<(), String> {
        let at = *self.revertible().first().ok_or("there is no remote change to undo")?;
        let before = p.clone();
        let e = &self.undo[at];
        if let Some(m) = &e.meta {
            p.meta.clone_from(m);
        }
        if let Some(s) = &e.settings {
            p.settings.clone_from(s);
        }
        for slot in &e.slots {
            match (p.scenarios.iter().position(|s| s.id == slot.id), &slot.content) {
                (Some(i), Some(old)) => {
                    let now = &mut p.scenarios[i];
                    let mut old = old.as_ref().clone();
                    for n in &mut old.nodes {
                        if let Some(m) = now.node(&n.id) {
                            (n.x, n.y) = (m.x, m.y);
                        }
                    }
                    old.name.clone_from(&now.name);
                    (old.locked, old.last_result) = (now.locked, now.last_result.take());
                    *now = old;
                }
                (Some(i), None) if p.scenarios.len() > 1 => {
                    p.scenarios.remove(i);
                }
                (None, Some(old)) => p.scenarios.insert(slot.index.min(p.scenarios.len()), old.as_ref().clone()),
                _ => {}
            }
        }
        p.active_scenario.clone_from(&e.active);
        ensure_active(p);
        let serial = e.serial;
        self.record(&before, p, ChangeKind::RevertMcp, Origin::Ui, None);
        if let Some(last) = self.undo.last_mut() {
            last.reverts = Some(serial);
        }
        Ok(())
    }
}
