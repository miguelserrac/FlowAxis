//! Behaviour of the blocks that are neither queues nor stations: delays,
//! resources kept across several steps, assignments, groups, copies and
//! assemblies, plus the interruption of services by urgent entities.

use super::*;
use crate::model::AssignOp;
use crate::rng::derived_key;

impl Engine {
    fn extra(&mut self, ent: u32) -> &mut Extra {
        self.ents[ent as usize].extra.get_or_insert_default()
    }
    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// An entity starts to wait inside a block.
    fn wait_in(&mut self, node: u32, ent: u32, key: QueueKey) {
        let e = &mut self.ents[ent as usize];
        e.mark = self.now;
        e.queue_key = key;
        self.nodes[node as usize].queue.insert((key, ent));
        self.add(node, C::Waiting, 1);
        self.waiting_total += 1;
        self.suspect |= self.holds(ent);
    }
    /// An entity that waited inside a block continues.
    fn wake(&mut self, node: u32, ent: u32) {
        let now = self.now;
        let e = &mut self.ents[ent as usize];
        e.stamp = 0;
        let waited = now - e.mark;
        e.wait_time += waited;
        e.mark = now;
        let key = e.queue_key;
        self.nodes[node as usize].queue.remove(&(key, ent));
        self.add(node, C::Waiting, -1);
        self.waiting_total -= 1;
        self.waited(node, waited);
    }

    // ------------------------------------------------------------------ delays

    pub(super) fn start_delay(&mut self, m: &CompiledModel, ent: u32, node: u32) {
        let CKind::Delay { duration, overrides } = &m.nodes[node as usize].kind else { return };
        let time = by_category(duration, overrides, self.ents[ent as usize].category).sample(&mut self.draw(ent, node, 0, Draw::Service));
        let order = self.next_seq();
        let e = &mut self.ents[ent as usize];
        e.queue_key = (OrderedFloat(self.now + time), order);
        let key = e.queue_key;
        self.nodes[node as usize].queue.insert((key, ent));
        self.add(node, C::Busy, 1);
        self.add(node, C::Wip, 1);
        self.schedule(time, Ev::Due { node, ent });
    }

    pub(super) fn on_due(&mut self, m: &CompiledModel, node: u32, ent: u32) {
        let key = self.ents[ent as usize].queue_key;
        self.nodes[node as usize].queue.remove(&(key, ent));
        self.add(node, C::Busy, -1);
        self.add(node, C::Wip, -1);
        self.acc[node as usize].served += 1;
        self.forward(m, ent, node);
    }

    // ------------------------------------------------- resources kept by entities

    /// Whether the units that an entity needs are free right now.
    pub(super) fn available(&self, node: u32) -> bool {
        self.choose(&self.m.nodes[node as usize].needs, &[], &mut SmallVec::new())
    }

    /// Finds free units for every need, trying the preferred pools first.
    pub(super) fn choose(&self, needs: &[CNeed], reserved: &[u32], taken: &mut Units) -> bool {
        let Some((first, rest)) = needs.split_first() else { return true };
        for p in &first.options {
            let rt = &self.nodes[*p as usize];
            let used: u32 = taken.iter().filter(|t| t.0 == *p).map(|t| t.1).sum();
            if rt.tally + used + first.units <= rt.target_open && !reserved.contains(p) {
                taken.push((*p, first.units));
                if self.choose(rest, reserved, taken) {
                    return true;
                }
                taken.pop();
            }
        }
        false
    }

    /// An entity that does not come from a queue asks for its resources.
    pub(super) fn ask(&mut self, m: &CompiledModel, ent: u32, node: u32) {
        let order = self.next_seq();
        let prio = self.ents[ent as usize].priority;
        self.add(node, C::Wip, 1);
        self.wait_in(node, ent, (OrderedFloat(-f64::from(prio)), order));
        self.count_request(m, node, 1);
        self.work.push_back(Work::Grant);
    }

    /// Requests of the first entity in each `seize` and at the head of the
    /// queues before it. All that wait in one block ask for the same, so if the
    /// first cannot be served neither can the rest.
    pub(super) fn heads(&mut self, m: &CompiledModel) -> SmallVec<[Request; 4]> {
        let mut out = SmallVec::new();
        for s in &m.seizers {
            if let Some(((prio, order), ent)) = self.nodes[*s as usize].queue.first() {
                let prio = Reverse(-prio.0 as i32);
                out.push((Reverse(m.nodes[*s as usize].need_priority), prio, *order, *s, *ent));
            }
            for q in m.feeders(*s) {
                let CKind::Queue(c) = &m.nodes[*q as usize].kind else { continue };
                if c.gated && self.nodes[*q as usize].target_open == 0 {
                    continue;
                }
                let Some(&(_, ent)) = self.nodes[*q as usize].queue.first() else { continue };
                if self.route(m, ent, *q) == *s {
                    let e = &self.ents[ent as usize];
                    out.push((Reverse(m.nodes[*s as usize].need_priority), Reverse(e.priority), e.entered, *s, ent));
                }
            }
        }
        out
    }

    /// Hands the units over to an entity, which goes on with them.
    pub(super) fn seize(&mut self, m: &CompiledModel, node: u32, ent: u32, units: Units) {
        let from = self.ents[ent as usize].last_node;
        if from == node {
            self.wake(node, ent);
            self.add(node, C::Wip, -1);
            self.count_request(m, node, -1);
        } else {
            // Straight from the queue before the block.
            self.leave_queue(ent, from);
            self.arrive(ent, node);
            for (p, _) in &units {
                self.acc[*p as usize].arrivals += 1;
            }
        }
        for (p, n) in &units {
            self.add(*p, C::Busy, *n as i32);
            self.acc[*p as usize].served += 1;
        }
        self.acc[node as usize].served += 1;
        self.extra(ent).held.extend(units);
        self.forward(m, ent, node);
    }

    pub(super) fn holds(&self, ent: u32) -> bool {
        self.ents[ent as usize].extra.as_ref().is_some_and(|x| !x.held.is_empty())
    }

    /// Gives units back to their pools.
    pub(super) fn give_back(&mut self, m: &CompiledModel, units: &[(u32, u32)]) {
        for (p, n) in units {
            self.nodes[*p as usize].tally -= n;
            self.add(*p, C::Busy, -(*n as i32));
            self.sync_pool(*p);
        }
        if !units.is_empty() {
            self.offer_units(m);
        }
    }

    /// Units appeared in a pool: serve the pending requests.
    pub(super) fn offer_units(&mut self, m: &CompiledModel) {
        self.work.push_back(Work::Grant);
        // What waits for another branch of a router may prefer this one now.
        for s in m.seizers.iter().filter(|s| !m.siblings(**s).is_empty()) {
            self.work.push_back(Work::Room(*s));
        }
    }

    /// Returns what an entity holds of the given pools, or everything.
    pub(super) fn release(&mut self, m: &CompiledModel, ent: u32, pools: &[u32]) {
        let Some(x) = &mut self.ents[ent as usize].extra else { return };
        let gone: Units = x.held.iter().copied().filter(|h| pools.is_empty() || pools.contains(&h.0)).collect();
        x.held.retain(|h| !pools.is_empty() && !pools.contains(&h.0));
        self.give_back(m, &gone);
    }

    /// What will be given back in the next step does not have to wait until
    /// there is room after it.
    pub(super) fn release_early(&mut self, m: &CompiledModel, ent: u32, mut next: u32) {
        while self.holds(ent) && m.passes_through(next) {
            if let CKind::Release(pools) = &m.nodes[next as usize].kind {
                self.release(m, ent, pools);
            }
            let [only] = m.out(next) else { return };
            next = m.edges[*only as usize].to;
        }
    }

    // ------------------------------------------------------------- assignments

    pub(super) fn assign(&mut self, ent: u32, node: u32, ops: &[CAssign]) {
        let mut draw = self.draw(ent, node, 0, Draw::Assign);
        let e = &mut self.ents[ent as usize];
        for o in ops {
            let value = match &o.value {
                CAttr::Const(v) => *v,
                CAttr::Sampled(d) => AttrVal::Num(d.sample(&mut draw)),
            };
            let number = |old: f64| match (o.op, value) {
                (AssignOp::Set, AttrVal::Num(v)) => v,
                (AssignOp::Add, AttrVal::Num(v)) => old + v,
                (AssignOp::Multiply, AttrVal::Num(v)) => old * v,
                _ => old,
            };
            match o.target {
                CField::Category => {
                    if let AttrVal::Sym(c) = value {
                        e.category = c as u16;
                        // A time drawn for the old category no longer applies.
                        e.presampled = (NONE, 0.0);
                    }
                }
                CField::Priority => e.priority = number(f64::from(e.priority)).round() as i32,
                CField::Attr(k) => {
                    let at = e.attrs.iter().position(|a| a.0 == k);
                    let old = at.map(|i| e.attrs[i].1);
                    let new = match (o.op, value) {
                        (AssignOp::Set, v) => v,
                        _ => AttrVal::Num(number(if let Some(AttrVal::Num(x)) = old { x } else { 0.0 })),
                    };
                    match at {
                        Some(i) => e.attrs[i].1 = new,
                        None => e.attrs.push((k, new)),
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ groups

    pub(super) fn join_batch(&mut self, m: &CompiledModel, ent: u32, node: u32, b: &CBatch) {
        let order = self.next_seq();
        let group = OrderedFloat(if b.by_category { f64::from(self.ents[ent as usize].category) } else { 0.0 });
        self.add(node, C::Wip, 1);
        self.wait_in(node, ent, (group, order));
        let size = self.nodes[node as usize].queue.range(((group, 0), 0)..=((group, u64::MAX), u32::MAX)).take(b.size as usize).count();
        if size == b.size as usize {
            self.close_batch(m, node, group);
        } else if size == 1 && b.max_wait.is_finite() {
            let stamp = (order as u32).max(1);
            self.ents[ent as usize].stamp = stamp;
            self.schedule(b.max_wait, Ev::Renege { ent, stamp });
        }
    }

    /// Everything gathered so far leaves as one.
    pub(super) fn close_batch(&mut self, m: &CompiledModel, node: u32, group: Time) {
        let CKind::Batch(b) = &m.nodes[node as usize].kind else { return };
        let members: Vec<u32> = self.nodes[node as usize].queue.range(((group, 0), 0)..=((group, u64::MAX), u32::MAX)).map(|q| q.1).collect();
        let Some(&first) = members.first() else { return };
        for e in &members {
            self.wake(node, *e);
            self.add(node, C::Wip, -1);
        }
        let priority = members.iter().map(|e| self.ents[*e as usize].priority).max().unwrap_or(0);
        self.next_id = self.next_id.wrapping_add(1);
        let visit = self.visits(first, node);
        let e = &self.ents[first as usize];
        let carrier = Entity {
            id: self.next_id,
            key: derived_key(e.key, m.nodes[node as usize].key, visit, 0),
            created_at: self.now,
            value_added_time: 0.0,
            wait_time: 0.0,
            priority,
            category: if b.category == NONE { e.category } else { b.category as u16 },
            route_pos: NONE,
            last_node: node,
            visits: SmallVec::new(),
            attrs: e.attrs.clone(),
            extra: Some(Box::new(Extra { members, ..Default::default() })),
            ..*e
        };
        self.carriers += 1;
        let carrier = self.ents.insert(carrier) as u32;
        self.acc[node as usize].served += 1;
        self.forward(m, carrier, node);
    }

    /// Undoes a group: its members go on by themselves.
    pub(super) fn split(&mut self, m: &CompiledModel, ent: u32, node: u32) {
        let grouped = self.ents[ent as usize].extra.as_ref().is_some_and(|x| !x.members.is_empty());
        if !grouped {
            self.acc[node as usize].served += 1;
            self.forward(m, ent, node);
            return;
        }
        let carrier = self.ents.remove(ent as usize);
        self.trace_exit(carrier.id);
        self.carriers -= 1;
        let mut x = *carrier.extra.unwrap_or_default();
        // The first member keeps what the group had taken.
        self.extra(x.members[0]).held.append(&mut x.held);
        for e in x.members {
            let member = &mut self.ents[e as usize];
            member.wait_time += carrier.wait_time;
            member.value_added_time += carrier.value_added_time;
            member.last_node = node;
            member.route_pos = NONE;
            self.visit(e, node);
            self.acc[node as usize].served += 1;
            self.forward(m, e, node);
        }
    }

    pub(super) fn duplicate(&mut self, m: &CompiledModel, ent: u32, node: u32, copies: u32) {
        let out = m.out(node);
        if out.is_empty() {
            return self.abandon(m, ent, node);
        }
        let visit = self.visits(ent, node);
        let mut all: SmallVec<[u32; 4]> = SmallVec::new();
        all.push(ent);
        for k in 1..=copies {
            let copy = self.copy(ent, node, visit, k);
            all.push(copy);
        }
        for (k, e) in all.into_iter().enumerate() {
            self.via = out[k % out.len()];
            self.ents[e as usize].route_pos = m.edges[self.via as usize].to;
            self.acc[node as usize].served += 1;
            self.forward(m, e, node);
        }
    }

    /// Copies an entity and, if it is a group, everything inside.
    fn copy(&mut self, ent: u32, node: u32, visit: u32, k: u32) -> u32 {
        let e = &self.ents[ent as usize];
        let (key, origin) = (derived_key(e.key, self.m.nodes[node as usize].key, visit, k), e.origin());
        let mut new = e.clone();
        let inside = new.extra.take().map_or_else(Vec::new, |x| x.members);
        let members: Vec<u32> = inside.into_iter().map(|e| self.copy(e, node, visit, k)).collect();
        self.next_id = self.next_id.wrapping_add(1);
        (new.id, new.key) = (self.next_id, key);
        if members.is_empty() {
            self.totals.copies += 1;
        } else {
            self.carriers += 1;
        }
        // Resources stay with the original.
        new.extra = Some(Box::new(Extra { members, origin: Some(origin), ..Default::default() }));
        self.ents.insert(new) as u32
    }

    // -------------------------------------------------------------- assemblies

    pub(super) fn join_assembly(&mut self, m: &CompiledModel, ent: u32, node: u32, a: &CAssembly) {
        let input = m.edges.get(self.via as usize).filter(|e| e.to == node).map_or(0, |e| e.input);
        let origin = self.ents[ent as usize].origin();
        let order = self.next_seq();
        // Pieces of one input are kept by origin only when it matters.
        let (order, limits) = if a.same_origin { (origin, (origin, origin)) } else { (order, (0, u64::MAX)) };
        self.add(node, C::Wip, 1);
        self.wait_in(node, ent, (OrderedFloat(f64::from(input)), order));
        let mut pieces: Vec<u32> = Vec::new();
        let inputs = (0..a.inputs.len() as u32).map(|k| (k + a.main) % a.inputs.len() as u32);
        for k in inputs {
            let (from, want) = (OrderedFloat(f64::from(k)), a.inputs[k as usize] as usize);
            let had = pieces.len();
            pieces.extend(self.nodes[node as usize].queue.range(((from, limits.0), 0)..=((from, limits.1), u32::MAX)).take(want).map(|q| q.1));
            if pieces.len() - had < want {
                return;
            }
        }
        for p in &pieces {
            self.wake(node, *p);
            self.add(node, C::Wip, -1);
        }
        let main = pieces[0];
        for p in &pieces[1..] {
            let held = self.ents[*p as usize].extra.as_mut().map(|x| std::mem::take(&mut x.held)).unwrap_or_default();
            if !held.is_empty() {
                self.extra(main).held.extend(held);
            }
            self.totals.merged += self.take_out(m, *p).len() as u64;
        }
        self.acc[node as usize].served += 1;
        self.forward(m, main, node);
    }

    /// Removes an entity from the system with everything it holds. A group
    /// comes out as its members.
    pub(super) fn take_out(&mut self, m: &CompiledModel, ent: u32) -> SmallVec<[Entity; 1]> {
        let mut out = SmallVec::new();
        let mut e = self.ents.remove(ent as usize);
        self.trace_exit(e.id);
        let Some(x) = e.extra.take() else {
            out.push(e);
            return out;
        };
        self.give_back(m, &x.held);
        if x.members.is_empty() {
            out.push(e);
            return out;
        }
        self.carriers -= 1;
        for one in x.members {
            for mut inner in self.take_out(m, one) {
                inner.wait_time += e.wait_time;
                inner.value_added_time += e.value_added_time;
                out.push(inner);
            }
        }
        out
    }

    // ------------------------------------------------------------ interruptions

    /// Channel that a more urgent entity may take from another one: the least
    /// urgent and, among equals, the one with most work left.
    pub(super) fn victim(&self, ent: u32, s: u32) -> Option<u32> {
        let CKind::Server(CServer { urgent_first: true, .. }) = &self.m.nodes[s as usize].kind else { return None };
        let rt = &self.nodes[s as usize];
        if rt.open > rt.target_open {
            return None;
        }
        let mine = self.ents[ent as usize].priority;
        rt.channels
            .iter()
            .enumerate()
            .filter(|(_, c)| c.on && !c.down && matches!(c.phase, Phase::WaitResource | Phase::Setup | Phase::Service))
            .map(|(i, c)| (self.ents[c.ent as usize].priority, Reverse(OrderedFloat(if c.running { c.ends_at } else { f64::INFINITY })), i as u32))
            .filter(|v| v.0 < mine)
            .min()
            .map(|v| v.2)
    }

    /// Suspends a service; the entity stays in the station.
    pub(super) fn interrupt(&mut self, m: &CompiledModel, s: u32, ch: u32) {
        let phase = self.nodes[s as usize].channels[ch as usize].phase;
        let phase = if phase == Phase::WaitResource {
            self.cancel_request(m, s, ch);
            self.nodes[s as usize].channels[ch as usize].resume
        } else {
            self.pause(s, ch);
            self.release_resources(m, s, ch);
            phase
        };
        let c = &mut self.nodes[s as usize].channels[ch as usize];
        let ent = std::mem::replace(&mut c.ent, NONE);
        c.phase = Phase::Idle;
        let paused = (phase, c.remaining, c.service_total);
        self.reclass(s, ch);
        self.extra(ent).paused = Some(paused);
        let order = self.next_seq();
        let key = (OrderedFloat(-f64::from(self.ents[ent as usize].priority)), order);
        self.wait_in(s, ent, key);
    }

    /// Continues the most urgent suspended service in a free channel.
    fn take_up(&mut self, m: &CompiledModel, s: u32) {
        let Some(&(_, ent)) = self.nodes[s as usize].queue.first() else { return };
        let Some(ch) = self.nodes[s as usize].channels.iter().position(Channel::free) else { return };
        self.wake(s, ent);
        let (phase, remaining, total) = self.extra(ent).paused.take().unwrap_or((Phase::Idle, 0.0, 0.0));
        let category = u32::from(self.ents[ent as usize].category);
        let c = &mut self.nodes[s as usize].channels[ch];
        (c.ent, c.remaining, c.service_total) = (ent, remaining, total);
        if phase == Phase::Idle {
            return self.seat(m, s, ch as u32);
        }
        c.last_category = category;
        self.proceed(m, s, ch as u32, phase);
    }

    /// Fills the free channels of a station that attends the urgent first,
    /// wherever they wait.
    pub(super) fn fill_urgent(&mut self, m: &CompiledModel, s: u32) {
        let mut skip: SmallVec<[u32; 4]> = SmallVec::new();
        while self.has_room(s) {
            let rt = &self.nodes[s as usize];
            let prio = |e: u32| i64::from(self.ents[e as usize].priority);
            let paused = rt.queue.first().map_or(i64::MIN, |q| prio(q.1));
            let holder = rt.waiters.iter().enumerate().map(|(i, w)| (prio(w.ent), Reverse(i))).max();
            let queued = self.best_feeder(s, &skip);
            let (h, q) = (holder.map_or(i64::MIN, |h| h.0), queued.map_or(i64::MIN, |q| q.0));
            if paused.max(h).max(q) == i64::MIN {
                break;
            }
            if paused >= h.max(q) {
                self.take_up(m, s);
            } else if let (true, Some((_, Reverse(i)))) = (h >= q, holder) {
                if let Some(w) = self.nodes[s as usize].waiters.remove(i) {
                    self.admit(m, w, s, s);
                }
            } else if let Some((_, q)) = queued {
                if self.release_one(m, q) {
                    self.work.push_back(Work::ReleaseQueue(q));
                } else {
                    skip.push(q);
                }
            }
        }
    }
}
