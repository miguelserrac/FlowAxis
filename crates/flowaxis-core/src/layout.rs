//! Simple left-to-right layout for models created without coordinates.

use crate::model::*;

const DX: f64 = 200.0;
const DY: f64 = 130.0;

/// Free position to the right of the rightmost node.
pub fn place_new_node(sc: &Scenario) -> (f64, f64) {
    sc.nodes
        .iter()
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .map_or((80.0, 200.0), |n| (n.x + DX, n.y))
}

/// True when positions are missing or most nodes overlap.
pub fn needs_layout(sc: &Scenario) -> bool {
    let n = sc.nodes.len();
    n > 1
        && sc
            .nodes
            .iter()
            .enumerate()
            .any(|(i, a)| sc.nodes[..i].iter().any(|b| (a.x - b.x).abs() < 20.0 && (a.y - b.y).abs() < 20.0))
}

/// Places nodes in columns by their distance from the sources; pools go below.
pub fn auto_layout(sc: &mut Scenario) {
    let n = sc.nodes.len();
    let pos = |id: &str| sc.nodes.iter().position(|x| x.id == id);
    let edges: Vec<(usize, usize)> = sc.edges.iter().filter_map(|e| Some((pos(&e.from)?, pos(&e.to)?))).collect();
    let mut rank = vec![usize::MAX; n];
    let mut frontier: Vec<usize> = (0..n).filter(|i| matches!(sc.nodes[*i].kind, NodeKind::Source(_))).collect();
    let mut depth = 0;
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for i in frontier {
            if rank[i] == usize::MAX {
                rank[i] = depth;
                next.extend(edges.iter().filter(|e| e.0 == i).map(|e| e.1));
            }
        }
        frontier = next;
        depth += 1;
    }
    // Exits stay at the far right.
    let last = rank.iter().copied().filter(|r| *r != usize::MAX).max().unwrap_or(0);
    let mut rows = vec![0usize; last + 1];
    let mut pools = 0;
    let mut bottom: f64 = 0.0;
    for (node, rank) in sc.nodes.iter_mut().zip(rank) {
        let r = match node.kind {
            NodeKind::ResourcePool(_) => continue,
            NodeKind::Sink(_) => last,
            _ if rank == usize::MAX => 0,
            _ => rank,
        };
        node.x = 80.0 + r as f64 * DX;
        node.y = 100.0 + rows[r] as f64 * DY;
        bottom = bottom.max(node.y);
        rows[r] += 1;
    }
    for node in &mut sc.nodes {
        if matches!(node.kind, NodeKind::ResourcePool(_)) {
            node.x = 80.0 + (pools + 1) as f64 * DX;
            node.y = bottom + 1.3 * DY;
            pools += 1;
        }
    }
}
