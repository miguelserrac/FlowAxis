//! Follows one entity through the network, for the live view.

use super::*;

/// Steps remembered of the route; older ones are dropped.
const ROUTE: usize = 60;

/// What the followed entity is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Doing {
    /// In line: in a queue, before a gate, for a group or for a resource.
    Waiting,
    /// In a channel, until its resources are free.
    WaitingResource,
    Setup,
    Service,
    /// Its channel is broken down.
    Stopped,
    /// Its service was suspended by somebody more urgent.
    Interrupted,
    /// Finished, but the next block has no room.
    Blocked,
    /// In a delay.
    Travelling,
}

/// Snapshot of the followed entity.
#[derive(Debug, Clone)]
pub struct Followed {
    pub node: u32,
    pub doing: Doing,
    pub category: u16,
    pub priority: i32,
    pub waited: f64,
    pub worked: f64,
    pub attrs: Vec<(u16, AttrVal)>,
    /// Units taken from each pool.
    pub held: Vec<(u32, u32)>,
    /// Size of the group in which it travels, or that it is.
    pub group: u32,
}

/// Entity being followed.
#[derive(Debug, Clone)]
pub struct Trail {
    pub id: u32,
    pub created_at: f64,
    /// Instant and block of each arrival.
    pub route: VecDeque<(f64, u32)>,
    /// Instant at which it left the system or joined another entity.
    pub left: Option<f64>,
}

impl Engine {
    /// Follows an entity by its identifier, or stops following. Returns false
    /// when it is not in the system.
    pub fn follow(&mut self, id: Option<u32>) -> bool {
        self.trail = None;
        let Some(id) = id else { return true };
        let Some((_, e)) = self.ents.iter().find(|(_, e)| e.id == id) else { return false };
        let here = self.carrier_of(id).map_or(e.last_node, |c| self.ents[c as usize].last_node);
        self.trail = Some(Box::new(Trail { id, created_at: e.created_at, route: VecDeque::from([(self.now, here)]), left: None }));
        true
    }
    pub fn trail(&self) -> Option<&Trail> {
        self.trail.as_deref()
    }

    /// Records a step of the followed entity, on its own or inside a group.
    pub(super) fn trace_step(&mut self, ent: u32, node: u32) {
        let Some(id) = self.trail.as_ref().map(|t| t.id) else { return };
        if self.ents[ent as usize].id != id && !self.contains(ent, id) {
            return;
        }
        let now = self.now;
        if let Some(t) = &mut self.trail {
            if t.route.len() == ROUTE {
                t.route.pop_front();
            }
            t.route.push_back((now, node));
        }
    }
    pub(super) fn trace_exit(&mut self, id: u32) {
        let now = self.now;
        if let Some(t) = self.trail.as_mut().filter(|t| t.id == id) {
            t.left = Some(now);
        }
    }

    /// Whether a group includes an entity, also inside another group.
    fn contains(&self, group: u32, id: u32) -> bool {
        let Some(x) = &self.ents[group as usize].extra else { return false };
        x.members.iter().any(|m| self.ents[*m as usize].id == id || self.contains(*m, id))
    }
    /// Outermost group that includes an entity.
    fn carrier_of(&self, id: u32) -> Option<u32> {
        let inside = |e: usize| self.ents.iter().any(|(_, g)| g.extra.as_ref().is_some_and(|x| x.members.contains(&(e as u32))));
        self.ents.iter().map(|(i, _)| i).find(|i| self.contains(*i as u32, id) && !inside(*i)).map(|i| i as u32)
    }

    /// State of the followed entity, while it is inside.
    pub fn followed(&self) -> Option<Followed> {
        let id = self.trail.as_ref().filter(|t| t.left.is_none())?.id;
        let (own, e) = self.ents.iter().find(|(_, e)| e.id == id)?;
        let carrier = self.carrier_of(id).map(|c| &self.ents[c as usize]);
        let outer = carrier.unwrap_or(e);
        let at = self.carrier_of(id).unwrap_or(own as u32);
        let node = outer.last_node;
        let doing = self.doing(at, node);
        let waiting = matches!(doing, Doing::Waiting | Doing::WaitingResource | Doing::Blocked | Doing::Interrupted);
        // The part already done of the current service counts too.
        let current = self.nodes[node as usize].channels.iter().find(|c| c.ent == at && c.phase == Phase::Service);
        let done = current.map_or(0.0, |c| c.service_total - if c.running { c.ends_at - self.now } else { c.remaining });
        let mut held: Vec<(u32, u32)> = Vec::new();
        for x in [e.extra.as_ref(), carrier.and_then(|c| c.extra.as_ref())].into_iter().flatten() {
            held.extend(x.held.iter());
        }
        Some(Followed {
            node,
            doing,
            category: e.category,
            priority: e.priority,
            // A group carries the time of its members until it is separated.
            waited: e.wait_time + carrier.map_or(0.0, |c| c.wait_time) + if waiting { self.now - outer.mark } else { 0.0 },
            worked: e.value_added_time + carrier.map_or(0.0, |c| c.value_added_time) + done.max(0.0),
            attrs: e.attrs.to_vec(),
            held,
            group: outer.extra.as_ref().map_or(0, |x| x.members.len() as u32),
        })
    }

    fn doing(&self, ent: u32, node: u32) -> Doing {
        let rt = &self.nodes[node as usize];
        if let Some(c) = rt.channels.iter().find(|c| c.ent == ent) {
            return match c.phase {
                _ if c.down => Doing::Stopped,
                Phase::WaitResource => Doing::WaitingResource,
                Phase::Setup => Doing::Setup,
                Phase::Blocked => Doing::Blocked,
                Phase::Idle | Phase::Service => Doing::Service,
            };
        }
        if self.nodes.iter().any(|n| n.waiters.iter().any(|w| w.ent == ent)) {
            return Doing::Blocked;
        }
        match self.m.nodes[node as usize].kind {
            CKind::Delay { .. } => Doing::Travelling,
            CKind::Server(_) => Doing::Interrupted,
            _ => Doing::Waiting,
        }
    }
}
