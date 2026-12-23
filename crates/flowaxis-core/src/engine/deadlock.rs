//! Detection of circular waits.
//!
//! A holder that cannot hand over its entity keeps its place until the next
//! node has room, and an entity keeps the resources it took until it reaches
//! the block that gives them back. When every holder of a group waits for
//! another one of the same group nothing will ever move again. The check is
//! optimistic: whatever could still progress is assumed to do so, and what is
//! left is stuck.

use super::*;
use std::collections::HashMap;

/// What an entity that holds resources needs to go on.
enum Spot {
    Moving,
    /// Room in one of these nodes.
    Room(Vec<u32>),
    /// The resources of this node.
    Units(u32),
    /// More entities at this node, to complete a group or an assembly.
    Company(u32),
}

struct Holder {
    ent: u32,
    node: u32,
    held: Units,
    spot: Spot,
}

/// What will happen sooner or later, as far as it can be told.
struct Outlook {
    /// Nodes that will have room.
    room: Vec<bool>,
    /// Units that each pool will be able to offer.
    units: Vec<u32>,
    /// Nodes that will let another entity out.
    emits: Vec<bool>,
    /// Entities kept by the blocks that only pass them on: block, entity and
    /// node whose room it waits for.
    passing: Vec<(u32, u32, u32)>,
}

impl Engine {
    /// Looks for holders that can never be served.
    pub(super) fn find_deadlock(&self) -> Option<Deadlock> {
        let n = self.nodes.len();
        let holders = self.holders();
        let o = self.outlook(&holders);
        let stuck = |c: &Channel| self.stuck(c, &o);
        let frozen: Vec<&Holder> = holders.iter().filter(|h| !self.moves(h, &o)).collect();
        if frozen.is_empty() && !self.nodes.iter().any(|r| r.channels.iter().any(stuck)) {
            return None;
        }
        // The culprits are the nodes that wait for each other in a circle.
        let mut waits: Vec<Vec<u32>> = vec![Vec::new(); n];
        let closed = |targets: Vec<u32>, to: &mut Vec<u32>| {
            for t in targets.into_iter().filter(|t| !o.room[*t as usize]) {
                if matches!(self.m.nodes[t as usize].kind, CKind::Seize) {
                    to.extend(self.lacking(t, &o));
                } else {
                    to.push(t);
                }
            }
        };
        for i in (0..n).filter(|i| !o.room[*i]) {
            let rt = &self.nodes[i];
            match &self.m.nodes[i].kind {
                CKind::Queue(_) => {
                    if let Some(q) = rt.queue.first() {
                        closed(self.targets(NONE, q.1), &mut waits[i]);
                    }
                }
                CKind::Server(_) => {
                    for c in &rt.channels {
                        match c.phase {
                            Phase::Blocked => closed(self.targets(c.waits_for, c.ent), &mut waits[i]),
                            Phase::WaitResource => waits[i].extend(self.lacking(i as u32, &o)),
                            _ => {}
                        }
                    }
                }
                _ => {
                    for w in o.passing.iter().filter(|w| w.0 == i as u32) {
                        closed(self.targets(w.2, w.1), &mut waits[i]);
                    }
                    closed(self.m.out(i as u32).iter().map(|e| self.m.edges[*e as usize].to).collect(), &mut waits[i]);
                }
            }
        }
        for h in &frozen {
            for (p, _) in &h.held {
                waits[*p as usize].push(h.node);
            }
            let to = &mut waits[h.node as usize];
            match &h.spot {
                Spot::Moving => {}
                Spot::Room(t) => closed(t.clone(), to),
                Spot::Units(s) => to.extend(self.lacking(*s, &o)),
                Spot::Company(b) => to.extend(self.m.upstream_pools(*b)),
            }
        }
        let mut nodes = on_cycles(&waits);
        nodes.retain(|i| !matches!(self.m.nodes[*i as usize].kind, CKind::Router { .. }));
        if nodes.is_empty() {
            nodes = frozen.iter().map(|h| h.node).collect();
            nodes.sort_unstable();
            nodes.dedup();
        }
        Some(Deadlock { time: self.now, nodes })
    }

    fn outlook(&self, holders: &[Holder]) -> Outlook {
        let n = self.nodes.len();
        let company = holders.iter().any(|h| matches!(h.spot, Spot::Company(_)));
        let waiters = self.nodes.iter().enumerate().flat_map(|(t, r)| r.waiters.iter().map(move |w| (w.node, w.ent, t as u32)));
        let passing = waiters.filter(|w| self.m.passes_through(w.0)).collect();
        let mut o = Outlook { room: vec![false; n], units: vec![0; n], emits: vec![false; n], passing };
        // Only those that did not move so far need to be looked at again.
        let mut still: Vec<&Holder> = holders.iter().collect();
        loop {
            still.retain(|h| !self.moves(h, &o));
            let mut units = self.m.peak.clone();
            for (p, k) in still.iter().flat_map(|h| &h.held) {
                units[*p as usize] = units[*p as usize].saturating_sub(*k);
            }
            let mut changed = units != o.units;
            o.units = units;
            for i in 0..n {
                let room = !o.room[i] && self.will_have_room(i as u32, &o);
                o.room[i] |= room;
                let emits = company && !o.emits[i] && self.will_emit(i as u32, &o);
                o.emits[i] |= emits;
                changed |= room || emits;
            }
            if !changed {
                return o;
            }
        }
    }

    fn stuck(&self, c: &Channel, o: &Outlook) -> bool {
        c.phase == Phase::Blocked && !self.any_room(&self.targets(c.waits_for, c.ent), o)
    }

    /// Entities that will never move, with their node.
    #[doc(hidden)]
    pub fn frozen(&self) -> Vec<(u32, u32)> {
        let holders = self.holders();
        let o = self.outlook(&holders);
        let channels = self.nodes.iter().flat_map(|r| &r.channels).filter(|c| self.stuck(c, &o)).map(|c| c.ent);
        let kept = holders.iter().filter(|h| !self.moves(h, &o)).map(|h| h.ent);
        channels.chain(kept).map(|e| (self.ents[e as usize].id, self.ents[e as usize].last_node)).collect()
    }
    #[doc(hidden)]
    pub fn whereabouts(&self) -> Vec<(u32, u32)> {
        self.ents.iter().map(|(_, e)| (e.id, e.last_node)).collect()
    }

    /// Entities that hold resources and what each one waits for.
    fn holders(&self) -> Vec<Holder> {
        let mut out = Vec::new();
        if !self.m.nodes.iter().any(|n| matches!(n.kind, CKind::Seize)) {
            return out;
        }
        let limbo: HashMap<u32, u32> =
            self.nodes.iter().enumerate().flat_map(|(t, r)| r.waiters.iter().filter(|w| w.ch == NONE).map(move |w| (w.ent, t as u32))).collect();
        // Whoever travels inside a group moves with it.
        let mut inside = HashMap::new();
        for (i, e) in &self.ents {
            for m in e.extra.iter().flat_map(|x| &x.members) {
                inside.insert(*m, i as u32);
            }
        }
        for (i, e) in &self.ents {
            let Some(x) = e.extra.as_ref().filter(|x| !x.held.is_empty()) else { continue };
            let mut top = i as u32;
            while let Some(up) = inside.get(&top) {
                top = *up;
            }
            out.push(Holder { ent: i as u32, node: self.ents[top as usize].last_node, held: x.held.clone(), spot: self.spot(top, limbo.get(&top)) });
        }
        out
    }

    fn spot(&self, ent: u32, asked: Option<&u32>) -> Spot {
        if let Some(t) = asked {
            return Spot::Room(self.targets(*t, ent));
        }
        let node = self.ents[ent as usize].last_node;
        match &self.m.nodes[node as usize].kind {
            CKind::Queue(q) if q.patience.is_none() => Spot::Room(self.m.out(node).iter().map(|e| self.m.edges[*e as usize].to).collect()),
            CKind::Server(_) => match self.nodes[node as usize].channels.iter().find(|c| c.ent == ent) {
                Some(c) if c.phase == Phase::Blocked => Spot::Room(self.targets(c.waits_for, ent)),
                Some(c) if c.phase == Phase::WaitResource => Spot::Units(node),
                _ => Spot::Moving,
            },
            CKind::Seize => Spot::Units(node),
            CKind::Batch(b) if b.max_wait.is_infinite() => Spot::Company(node),
            CKind::Assembly(_) => Spot::Company(node),
            _ => Spot::Moving,
        }
    }

    fn moves(&self, h: &Holder, o: &Outlook) -> bool {
        match &h.spot {
            Spot::Moving => true,
            Spot::Room(t) => self.any_room(t, o),
            Spot::Units(s) => self.lacking(*s, o).is_empty(),
            Spot::Company(b) => self.completes(*b, o),
        }
    }

    /// Pools that will never be able to serve a request of this node.
    fn lacking(&self, node: u32, o: &Outlook) -> Vec<u32> {
        let mut out = Vec::new();
        for n in &self.m.nodes[node as usize].needs {
            if n.options.iter().all(|p| o.units[*p as usize] < n.units) {
                out.extend(&n.options);
            }
        }
        out
    }

    fn any_room(&self, nodes: &[u32], o: &Outlook) -> bool {
        nodes.iter().any(|t| o.room[*t as usize])
    }

    /// Destinations that would release an entity: the one it waits for, or
    /// every alternative when the decision is still open.
    fn targets(&self, asked: u32, ent: u32) -> Vec<u32> {
        let e = &self.ents[ent as usize];
        if asked != NONE && self.nodes[asked as usize].waiters.iter().any(|w| w.ent == ent && !w.flexible) {
            return vec![asked];
        }
        if e.route_pos != NONE {
            return vec![e.route_pos];
        }
        self.m.out(e.last_node).iter().map(|x| self.m.edges[*x as usize].to).collect()
    }

    fn will_have_room(&self, i: u32, o: &Outlook) -> bool {
        let rt = &self.nodes[i as usize];
        match &self.m.nodes[i as usize].kind {
            CKind::Queue(q) => {
                !q.blocking
                    || (rt.queue.len() as u32) < q.capacity
                    || q.patience.is_some()
                    || rt.queue.first().is_some_and(|(_, head)| self.any_room(&self.targets(NONE, *head), o))
            }
            CKind::Server(_) => {
                let served = self.lacking(i, o).is_empty();
                rt.channels.iter().any(|c| match c.phase {
                    Phase::Blocked => self.any_room(&self.targets(c.waits_for, c.ent), o),
                    Phase::WaitResource => served,
                    _ => true,
                })
            }
            CKind::Seize => self.lacking(i, o).is_empty(),
            CKind::Router { .. } => self.next_has_room(i, o),
            // Blocks without resources to offer accept from anyone but a queue.
            _ if self.m.passes_through(i) => {
                let leaves = |w: &(u32, u32, u32)| w.0 != i || self.any_room(&self.targets(w.2, w.1), o);
                if !o.passing.iter().all(leaves) {
                    return false;
                }
                self.next_has_room(i, o) || self.m.out(i).iter().any(|e| matches!(self.m.nodes[self.m.edges[*e as usize].to as usize].kind, CKind::Seize))
            }
            _ => true,
        }
    }

    fn next_has_room(&self, i: u32, o: &Outlook) -> bool {
        self.m.out(i).iter().any(|e| o.room[self.m.edges[*e as usize].to as usize])
    }

    /// Whether more entities will reach a node.
    fn supplied(&self, i: u32, o: &Outlook) -> bool {
        self.m.edges.iter().any(|e| e.to == i && o.emits[e.from as usize])
            || self.m.nodes.iter().any(|n| matches!(&n.kind, CKind::Queue(q) if q.divert == i || q.renege_to == i))
    }

    /// Whether a group or an assembly will get what it is missing.
    fn completes(&self, i: u32, o: &Outlook) -> bool {
        let CKind::Assembly(a) = &self.m.nodes[i as usize].kind else { return self.supplied(i, o) };
        self.m.edges.iter().filter(|e| e.to == i).all(|e| {
            let k = OrderedFloat(f64::from(e.input));
            let have = self.nodes[i as usize].queue.range(((k, 0), 0)..=((k, u64::MAX), u32::MAX)).count();
            o.emits[e.from as usize] || (!a.same_origin && have >= a.inputs[e.input as usize] as usize)
        })
    }

    fn will_emit(&self, i: u32, o: &Outlook) -> bool {
        let a = &self.acc[i as usize];
        let some = || a.get(C::Wip) > 0 || self.supplied(i, o);
        match &self.m.nodes[i as usize].kind {
            CKind::Source(s) => self.nodes[i as usize].tally < s.limit || a.get(C::Waiting) > 0,
            CKind::Queue(_) => some() && self.next_has_room(i, o),
            CKind::Server(_) => o.room[i as usize] && some(),
            CKind::Seize => some() && (self.lacking(i, o).is_empty() || a.get(C::Wip) as usize > self.nodes[i as usize].queue.len()),
            CKind::Delay { .. } | CKind::Router { .. } => some(),
            CKind::Batch(_) | CKind::Assembly(_) => self.completes(i, o) || a.get(C::Wip) as usize > self.nodes[i as usize].queue.len(),
            CKind::Release(_) | CKind::Assign(_) | CKind::Separate { .. } => some() && o.room[i as usize],
            CKind::Pool | CKind::Sink { .. } => false,
        }
    }
}
