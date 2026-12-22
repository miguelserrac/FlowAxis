//! Deterministic random substreams.
//!
//! Every `(master seed, replica, node, lane)` tuple owns an independent
//! generator. Streams are keyed by the *identifier* of the node, not by its
//! position, so two scenarios that share a node also share its random numbers
//! (common random numbers) even when other nodes were added or removed.

use rand_core::{Rng as _, SeedableRng};
use rand_xoshiro::Xoshiro256PlusPlus;

/// Purpose of a substream inside a node.
#[derive(Clone, Copy)]
pub enum Lane {
    /// Arrivals, services or routing decisions.
    Main = 1,
    /// Entity classes and attributes, setup times.
    Aux = 2,
    /// Failures and repairs, patience.
    Chaos = 3,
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

#[derive(Clone, Debug)]
pub struct Stream(Xoshiro256PlusPlus);

impl Stream {
    pub fn new(master: u64, replica: u32, node_key: u64, lane: Lane) -> Self {
        let seed = mix(mix(mix(master) ^ u64::from(replica)).wrapping_add(node_key) ^ ((lane as u64) << 56));
        Self(Xoshiro256PlusPlus::seed_from_u64(seed))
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
