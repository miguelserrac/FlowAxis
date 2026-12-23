//! Consistency checks of the engine, used by the randomised tests.

use super::*;

impl Engine {
    /// Verifies that counters, places and resources agree with each other and
    /// that nobody waits for something that is already available.
    #[doc(hidden)]
    pub fn audit(&self) -> Result<(), String> {
        let mut inside = 0;
        // Entities travelling inside others.
        let packed: usize = self.ents.iter().filter_map(|(_, e)| e.extra.as_ref()).map(|x| x.members.len()).sum();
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
                    expect("held outside", outside[i], 0)?;
                    inside += rt.queue.len();
                    expect("queue length", a.get(C::Waiting), rt.queue.len() as u32)?;
                    expect("queue content", a.get(C::Wip), rt.queue.len() as u32)?;
                    if rt.queue.len() as u32 > q.capacity {
                        return Err(format!("node {i}: over capacity"));
                    }
                }
                CKind::Server(_) => {
                    let count = |f: &dyn Fn(&Channel) -> bool| rt.channels.iter().filter(|c| f(c)).count() as u32;
                    let seated = count(&|c| c.ent != NONE);
                    let paused = rt.queue.len() as u32;
                    inside += (seated + paused) as usize;
                    expect("seated entities", a.get(C::Wip), seated + paused)?;
                    expect("interrupted entities", a.get(C::Waiting), paused)?;
                    if paused > 0 && rt.channels.iter().any(Channel::free) {
                        return Err(format!("node {i}: an interrupted service waits although there is room"));
                    }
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
                        for (p, units) in &c.holds {
                            held[*p as usize] += units;
                        }
                        for n in self.m.nodes[i].needs.iter().filter(|_| pending) {
                            asked[n.options[0] as usize] += 1;
                        }
                    }
                }
                CKind::Source(_) => {
                    inside += outside[i] as usize;
                    expect("held outside", a.get(C::Waiting), outside[i])?;
                }
                CKind::Delay { .. } => {
                    inside += rt.queue.len() + outside[i] as usize;
                    expect("delayed entities", a.get(C::Busy), rt.queue.len() as u32)?;
                    expect("held after the delay", a.get(C::Waiting), outside[i])?;
                    expect("delay content", a.get(C::Wip), rt.queue.len() as u32 + outside[i])?;
                }
                CKind::Router { .. } | CKind::Pool => {}
                k => {
                    let here = rt.queue.len() as u32 + outside[i];
                    inside += here as usize;
                    expect("waiting entities", a.get(C::Waiting), here)?;
                    expect("content", a.get(C::Wip), here)?;
                    if matches!(k, CKind::Seize) {
                        for n in &self.m.nodes[i].needs {
                            asked[n.options[0] as usize] += rt.queue.len() as u32;
                        }
                    }
                }
            }
        }
        for (p, units) in self.ents.iter().filter_map(|(_, e)| e.extra.as_ref()).flat_map(|x| &x.held) {
            held[*p as usize] += units;
        }
        for (i, rt) in self.nodes.iter().enumerate().filter(|(i, _)| matches!(self.m.nodes[*i].kind, CKind::Pool)) {
            let a = &self.acc[i];
            let state = (rt.tally, a.get(C::Busy), a.get(C::Waiting), a.get(C::Open));
            let wanted = (held[i], held[i], asked[i], rt.target_open.max(held[i]));
            if state != wanted {
                return Err(format!("pool {i} at {}: {state:?} instead of {wanted:?}", self.now));
            }
        }
        if waiting_resources != self.requests.len() || inside + packed != self.ents.len() {
            return Err(format!("{waiting_resources} requests of {}, {inside} + {packed} entities of {}", self.requests.len(), self.ents.len()));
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
            let queue = matches!(&self.m.nodes[i].kind, CKind::Queue(q) if !q.gated || rt.target_open > 0);
            if !queue {
                continue;
            }
            let out = self.m.out(i as u32);
            let next = if e.route_pos != NONE { e.route_pos } else if out.len() == 1 { self.m.edges[out[0] as usize].to } else { NONE };
            if next != NONE && !matches!(self.m.nodes[next as usize].kind, CKind::Router { .. } | CKind::Seize) && next != i as u32 && self.can_accept(next) {
                return Err(format!("node {i} at {}: the head of the queue could move to {next}", self.now));
            }
        }
        Ok(())
    }

    /// Entities that keep a channel after finishing, or resources while they
    /// wait for room or for more resources, with the instant at which they
    /// started to wait.
    #[doc(hidden)]
    pub fn blocked_since(&self) -> Vec<(u32, u32, f64)> {
        let mut out = Vec::new();
        for (i, rt) in self.nodes.iter().enumerate() {
            for c in rt.channels.iter().filter(|c| c.phase == Phase::Blocked) {
                let e = &self.ents[c.ent as usize];
                out.push((i as u32, e.id, e.mark));
            }
            let asking = rt.queue.iter().map(|q| q.1).filter(|_| matches!(self.m.nodes[i].kind, CKind::Seize));
            for ent in rt.waiters.iter().filter(|w| w.ch == NONE).map(|w| w.ent).chain(asking).filter(|e| self.holds(*e)) {
                let e = &self.ents[ent as usize];
                out.push((e.last_node, e.id, e.mark));
            }
        }
        out
    }
}
