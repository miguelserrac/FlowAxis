//! Prints the main indicators of every bundled template:
//! `cargo run --release -p flowaxis-core --example templates`

use flowaxis_core::templates::{build, Lang, Template};
use flowaxis_core::*;

fn main() -> Result<(), String> {
    for t in [Template::Clinic, Template::Supermarket, Template::Factory, Template::Warehouse] {
        let p = build(t, Lang::En);
        println!("\n== {}", p.meta.name);
        for s in &p.scenarios {
            let r = run_monte_carlo(s, &p.settings.calendar, &p.settings.run, &Control::default())?;
            let k = |n: &str| r.kpi(n).unwrap_or(f64::NAN);
            println!(
                "{:28} thr {:6.1}/h  wip {:6.1}  wait {:6.1} min  p95 {:6.1} min  SLA {:5.1}%  abandon {:4.1}%  eff {:4.1}%  cost {:7.1}/h",
                s.name,
                k("throughput_per_hour"),
                k("wip_mean"),
                k("wait_mean") / 60.0,
                k("wait_p95") / 60.0,
                k("sla_pct"),
                k("abandon_pct"),
                k("efficiency_pct"),
                k("total_cost_per_hour"),
            );
            println!(
                "    {} events in {} ms ({:.1} M events/s), engine heap {} KiB",
                r.events,
                r.elapsed_ms,
                r.events as f64 / 1e3 / r.elapsed_ms.max(1) as f64,
                r.engine_bytes / 1024
            );
            for b in r.bottlenecks.iter().take(4) {
                println!("    {:12} score {:5.1} rho {:.2} wait share {:.2} {:?} {:?}", b.node_id, b.score, b.rho, b.wait_share, b.cause, b.related_node);
            }
        }
    }
    Ok(())
}
