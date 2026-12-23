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
pub mod describe;
pub mod diagram;
pub mod dist;
pub mod edit;
pub mod engine;
pub mod fit;
pub mod import;
pub mod layout;
pub mod live;
pub mod model;
pub mod monte_carlo;
pub mod optimize;
pub mod persist;
pub mod queueing;
pub mod report;
pub mod rng;
pub mod sensitivity;
pub mod sizing;
pub mod special;
pub mod stats;
pub mod study;
pub mod summary;
pub mod templates;
pub mod text;
pub mod traffic;
pub mod validate;
pub mod warmup;

pub use compare::{compare_scenarios, Comparison};
pub use model::*;
pub use monte_carlo::{run_monte_carlo, Control, MonteCarloResult};
pub use optimize::{optimize, OptimizeRequest, OptimizeResult};
pub use validate::{validate, Issue, Severity};
