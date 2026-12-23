//! Consistency checks of the engine, used by the randomised tests.

use super::*;

impl Engine {
    /// Verifies that counters, places and resources agree with each other and
    /// that nobody waits for something that is already available.
    #[doc(hidden)]
    pub fn audit(&self) -> Result<(), String> {
        let mut inside = 0;
        let mut held = vec![0u32; self.nodes.len()];
        let mut asked = vec![0u32; self.nodes.len()];
        let mut outside = vec![0u32; self.nodes.len()];
        for w in self.nodes.iter().flat_map(|n| &n.waiters).filter(|w| w.ch == NONE) {
            outside[w.node as usize] += 1;
        }
        let mut waiting_resources = 0;
        for (i, rt) in self.nodes.iter().enumerate() {
            let a = &self.acc[i];
            let expect = |what: &str, found: u32, wanted: u32| {
                if found == wanted { Ok(()) } else { Err(format!("node {i} at {}: {what} is {found} instead of {wanted}", self.now)) }
            };
            expect("holders blocked", a.get(C::BlockedOnMe), rt.waiters.len() as u32)?;
            match &self.m.nodes[i].kind {
                CKind::Queue(q) => {
                    inside += rt.queue.len();
                    expect("queue length", a.get(C::Waiting), rt.queue.len() as u32)?;
                    expect("queue content", a.get(C::Wip), rt.queue.len() as u32)?;
                    if rt.queue.len() as u32 > q.capacity {
                        return Err(format!("node {i}: over capacity"));
                    }
                }
                CKind::Server(cfg) => {
                    let count = |f: &dyn Fn(&Channel) -> bool| rt.channels.iter().filter(|c| f(c)).count() as u32;
                    let seated = count(&|c| c.ent != NONE);
                    inside += seated as usize;
                    expect("seated entities", a.get(C::Wip), seated)?;
                    expect("open channels", a.get(C::Open), count(&|c| c.on))?;
                    expect("open tally", rt.open, count(&|c| c.on))?;
                    expect("busy", a.get(C::Busy), count(&|c| c.on && !c.down && c.phase == Phase::Service))?;
                    expect("blocked", a.get(C::Blocked), count(&|c| c.on && c.phase == Phase::Blocked))?;
                    expect("idle over capacity", count(&|c| c.on && c.ent == NONE).min(rt.open.saturating_sub(rt.target_open)), 0)?;
                    for c in rt.channels.iter() {
                        if (c.ent == NONE) != (c.phase == Phase::Idle) {
                            return Err(format!("node {i}: phase {:?} with entity {}", c.phase, c.ent));
                        }
                        if c.on && !c.down && !c.running && matches!(c.phase, Phase::Service | Phase::Setup) {
                            return Err(format!("node {i}: a channel stopped without a reason"));
                        }
                        let pending = c.on && c.phase == Phase::WaitResource;
                        waiting_resources += usize::from(pending);
                        for (p, units) in &cfg.needs {
                            held[*p as usize] += if c.holds { *units } else { 0 };
                            asked[*p as usize] += u32::from(pending);
                        }
                    }
                }
                CKind::Source(_) => {
                    inside += outside[i] as usize;
                    expect("held outside", a.get(C::Waiting), outside[i])?;
                }
                _ => {}
            }
        }
        for (i, rt) in self.nodes.iter().enumerate().filter(|(i, _)| matches!(self.m.nodes[*i].kind, CKind::Pool)) {
            let a = &self.acc[i];
            let state = (rt.tally, a.get(C::Busy), a.get(C::Waiting), a.get(C::Open));
            let wanted = (held[i], held[i], asked[i], rt.target_open.max(held[i]));
            if state != wanted {
                return Err(format!("pool {i} at {}: {state:?} instead of {wanted:?}", self.now));
            }
        }
        if waiting_resources != self.requests.len() || inside != self.ents.len() {
            return Err(format!("{waiting_resources} requests of {}, {inside} entities of {}", self.requests.len(), self.ents.len()));
        }
        self.audit_progress()
    }

    /// Nobody waits for a place that is free.
    fn audit_progress(&self) -> Result<(), String> {
        for (i, rt) in self.nodes.iter().enumerate() {
            if !rt.waiters.is_empty() && self.has_room(i as u32) {
                return Err(format!("node {i} at {}: a holder waits although there is room", self.now));
            }
            let Some((_, head)) = rt.queue.first() else { continue };
            let e = &self.ents[*head as usize];
            let out = self.m.out(i as u32);
            let next = if e.route_pos != NONE { e.route_pos } else if out.len() == 1 { self.m.edges[out[0] as usize].to } else { NONE };
            if next != NONE && !matches!(self.m.nodes[next as usize].kind, CKind::Router { .. }) && next != i as u32 && self.can_accept(next) {
                return Err(format!("node {i} at {}: the head of the queue could move to {next}", self.now));
            }
        }
        Ok(())
    }

    /// Entities that hold a channel after finishing, with the instant at which
    /// they started to wait.
    #[doc(hidden)]
    pub fn blocked_since(&self) -> Vec<(u32, u32, f64)> {
        let mut out = Vec::new();
        for (i, rt) in self.nodes.iter().enumerate() {
            for c in rt.channels.iter().filter(|c| c.phase == Phase::Blocked) {
                let e = &self.ents[c.ent as usize];
                out.push((i as u32, e.id, e.mark));
            }
        }
        out
    }
}
