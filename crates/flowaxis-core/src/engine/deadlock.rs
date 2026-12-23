//! Detection of circular waits.
//!
//! A holder that cannot hand over its entity keeps its place until the next
//! node has room. When every holder of a group waits for another one of the
//! same group nothing will ever move again. The check is optimistic: whatever
//! could still progress is assumed to do so, and what is left is stuck.

use super::*;

impl Engine {
    /// Looks for holders that can never be served.
    pub(super) fn find_deadlock(&self) -> Option<Deadlock> {
        let n = self.nodes.len();
        // Nodes where room will appear sooner or later.
        let mut room = vec![false; n];
        while (0..n).fold(false, |any, i| {
            let new = !room[i] && self.will_have_room(i as u32, &room);
            room[i] |= new;
            any || new
        }) {}
        let stuck = |i: u32| {
            self.nodes[i as usize].channels.iter().any(|c| c.phase == Phase::Blocked && !self.any_room(&self.targets(c.waits_for, c.ent), &room))
        };
        if !(0..n as u32).any(stuck) {
            return None;
        }
        // The culprits are the nodes that wait for each other in a circle.
        let waits: Vec<Vec<u32>> = (0..n as u32)
            .map(|i| {
                if room[i as usize] {
                    return Vec::new();
                }
                let mut to: Vec<u32> = match &self.m.nodes[i as usize].kind {
                    CKind::Queue(_) => self.nodes[i as usize].queue.first().map_or_else(Vec::new, |q| self.targets(NONE, q.1)),
                    CKind::Router { .. } => self.m.out(i).iter().map(|e| self.m.edges[*e as usize].to).collect(),
                    _ => self.nodes[i as usize].channels.iter().filter(|c| c.phase == Phase::Blocked).flat_map(|c| self.targets(c.waits_for, c.ent)).collect(),
                };
                to.retain(|t| !room[*t as usize]);
                to
            })
            .collect();
        let mut nodes = on_cycles(&waits);
        nodes.retain(|i| !matches!(self.m.nodes[*i as usize].kind, CKind::Router { .. }));
        Some(Deadlock { time: self.now, nodes })
    }

    fn any_room(&self, nodes: &[u32], room: &[bool]) -> bool {
        nodes.iter().any(|t| room[*t as usize])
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

    fn will_have_room(&self, i: u32, room: &[bool]) -> bool {
        let rt = &self.nodes[i as usize];
        match &self.m.nodes[i as usize].kind {
            CKind::Queue(q) => {
                !q.blocking
                    || (rt.queue.len() as u32) < q.capacity
                    || q.patience.is_some()
                    || rt.queue.first().is_some_and(|(_, head)| self.any_room(&self.targets(NONE, *head), room))
            }
            CKind::Server(_) => rt.channels.iter().any(|c| c.phase != Phase::Blocked || self.any_room(&self.targets(c.waits_for, c.ent), room)),
            CKind::Router { .. } => self.m.out(i).iter().any(|e| room[self.m.edges[*e as usize].to as usize]),
            _ => true,
        }
    }
}
