//! Drawings of a model that do not need the interface.

use crate::model::Scenario;
use serde::{Deserialize, Serialize};

/// Miniature of a diagram: enough to recognise a project in a list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Thumbnail {
    /// Type and position of each block.
    pub nodes: Vec<(String, i32, i32)>,
    /// Connections, as positions in `nodes`.
    pub edges: Vec<(u32, u32)>,
}

/// Blocks beyond this number are not distinguishable in a miniature.
const MAX_NODES: usize = 150;

pub fn thumbnail(sc: &Scenario) -> Thumbnail {
    let nodes: Vec<_> = sc.nodes.iter().take(MAX_NODES).collect();
    let at = |id: &str| nodes.iter().position(|n| n.id == id).map(|i| i as u32);
    Thumbnail {
        edges: sc.edges.iter().filter_map(|e| Some((at(&e.from)?, at(&e.to)?))).collect(),
        nodes: nodes.iter().map(|n| (n.kind.label().to_string(), n.x.round() as i32, n.y.round() as i32)).collect(),
    }
}
