//! FlowAxis simulation engine.
//!
//! A pure-Rust, offline and deterministic discrete-event simulator for queueing
//! networks and operational flows, with Monte Carlo statistics, bottleneck
//! diagnosis, scenario comparison and capacity optimisation. It has no
//! dependency on the user interface or the network.

pub mod bottleneck;
pub mod calendar;
pub mod compare;
pub mod compile;
pub mod diagram;
pub mod dist;
pub mod edit;
pub mod engine;
pub mod layout;
pub mod live;
pub mod model;
pub mod monte_carlo;
pub mod optimize;
pub mod persist;
pub mod rng;
pub mod special;
pub mod stats;
pub mod study;
pub mod templates;
pub mod traffic;
pub mod validate;

pub use compare::{compare_scenarios, Comparison};
pub use model::*;
pub use monte_carlo::{run_monte_carlo, Control, MonteCarloResult};
pub use optimize::{optimize, OptimizeRequest, OptimizeResult};
pub use validate::{validate, Issue, Severity};
