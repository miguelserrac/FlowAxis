# Changelog

All notable changes to FlowAxis are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.0] - 2026-12-22

First public release.

### Added
- **Discrete-event engine** in Rust: Poisson, renewal and hourly non-homogeneous arrivals, batches, priorities and typed attributes; nine probability distributions; finite and infinite queues with FIFO, LIFO, priority and SPT disciplines; balking, reneging and blocking; multi-channel stations with weekly shifts, set-up times and MTBF/MTTR failures; shared resource pools; probabilistic, conditional, shortest-queue, round-robin and overflow routing; sinks with SLA targets.
- **Monte Carlo** replications in parallel with 95% confidence intervals, bounded-memory histograms and percentiles, warm-up removal and a P10–P90 band over time.
- **Bottleneck diagnosis** with a severity index and its root cause, and one-click *Clone and try +1 capacity*.
- **Scenario comparison** on common random numbers with paired 95% significance, model differences, wait distributions and total system cost.
- **Optimizer** of station and pool capacities with an interactive Pareto frontier: exhaustive for small spaces, guided search for large ones.
- **Studio** canvas: drag-and-drop blocks, Bézier connections, multiple selection, undo/redo, live animated entities, playback from x1 to maximum speed and a bottleneck heat map.
- **Resources & Shifts** editor with a paintable 7×24 weekly grid.
- Four templates: clinic, supermarket, factory and warehouse.
- Local **MCP server** (Streamable HTTP on `127.0.0.1` and stdio through `--mcp-bridge`) with 16 typed tools, live changes in the workspace and *Undo MCP*.
- Spanish and English interface, dark and light themes, four accent colors, `.flowaxis` project files and session recovery.

[1.0.0]: https://github.com/miguelserrac/FlowAxis/releases/tag/v1.0.0
