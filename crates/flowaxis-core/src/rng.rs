//! Deterministic random substreams.
//!
//! Every `(master seed, replica, node, lane)` tuple owns an independent
//! generator. Streams are keyed by the *identifier* of the node, not by its
//! position, so two scenarios that share a node also share its random numbers
//! (common random numbers) even when other nodes were added or removed.
//!
//! What happens to an entity (services, setups, patience, routing) does not
//! come from the stream of the node, which would depend on the order in which
//! entities reach it, but from a generator derived from the entity itself: its
//! source, its arrival number, the block and the visit. The same entity
//! therefore gets the same draws in every scenario.

use rand_core::{Rng as _, SeedableRng};
use rand_xoshiro::Xoshiro256PlusPlus;

/// Purpose of a substream inside a node.
#[derive(Clone, Copy)]
pub enum Lane {
    /// Arrival times.
    Main = 1,
    /// Entity classes and attributes.
    Aux = 2,
    /// Failures and repairs of one channel.
    Chaos = 3,
}

/// Purpose of a draw that belongs to an entity.
#[derive(Clone, Copy)]
pub enum Draw {
    Service = 11,
    Setup = 12,
    Patience = 13,
    Route = 14,
    Assign = 15,
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Stable 64-bit hash of a node identifier (FNV-1a).
pub fn hash_id(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Identity of an entity for random draws: source and arrival number.
pub fn entity_key(master: u64, replica: u32, source_key: u64, arrival: u32) -> u64 {
    mix(mix(mix(master ^ 0x51_7cc1_b727_220a) ^ u64::from(replica)).wrapping_add(source_key)).wrapping_add(u64::from(arrival))
}

/// Identity of the `k`-th entity made from another one at a node.
pub fn derived_key(parent: u64, node_key: u64, visit: u32, k: u32) -> u64 {
    mix(mix(parent.wrapping_add(1) ^ node_key).wrapping_add(u64::from(visit) << 32 | u64::from(k)))
}

#[derive(Clone, Debug)]
pub struct Stream(Xoshiro256PlusPlus);

impl Stream {
    pub fn new(master: u64, replica: u32, node_key: u64, lane: Lane) -> Self {
        let seed = mix(mix(mix(master) ^ u64::from(replica)).wrapping_add(node_key) ^ ((lane as u64) << 56));
        Self(Xoshiro256PlusPlus::seed_from_u64(seed))
    }
    /// Generator of one draw of an entity at a node, on its `visit`-th visit.
    #[inline]
    pub fn draw(entity: u64, node_key: u64, visit: u32, what: Draw) -> Self {
        let place = node_key ^ (u64::from(visit) << 8) ^ ((what as u64) << 56);
        Self(Xoshiro256PlusPlus::seed_from_u64(mix(mix(entity) ^ place)))
    }
    /// Uniform draw in the open interval (0, 1).
    #[inline]
    pub fn u01(&mut self) -> f64 {
        ((self.0.next_u64() >> 11) as f64 + 0.5) * (1.0 / 9_007_199_254_740_992.0)
    }
    #[inline]
    pub fn exp(&mut self, mean: f64) -> f64 {
        -mean * libm::log(self.u01())
    }
}
