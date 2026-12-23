# Changelog

All notable changes to FlowAxis are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - Unreleased

> **Numeric results change with respect to 0.1.0.** Random values now belong to each entity instead of to each station, so the same seed gives different figures (with the same statistical meaning). Results stored by 0.1.0 are shown as out of date until they are run again.

### Fixed
- **Deadlocks were silent.** Blocks that wait for each other in a circle (for example, rework through a small blocking queue) froze the replication while the indicators still looked healthy. They are now detected exactly, the replication stops, and the instant and the blocks involved are shown in Studio, Monte Carlo, Compare, Optimize and MCP. Loops that could lock are announced before simulating.
- **Overload was silent.** A warning based on the traffic equations appears before simulating, and another one after the run when a queue keeps growing.
- **Waiting times hid whoever had not finished.** The number of entities still inside and their mean and maximum age are reported, with a warning when they matter.
- **Incomplete common random numbers.** Service, setup, patience and routing draws now depend on the entity and not on the order in which services start.
- Undo and redo work in every view and cover the model, the schedules, the project settings and the scenarios. Deleting a scenario can be undone.
- Comparisons and optimisations are stored in the project and marked as out of date when the model or the calendar changes. Changing the calendar now also marks Monte Carlo results.
- A queue with several outputs could leave a free station idle; it now feeds the first free one.
- An entity held by a shortest-queue or overflow router kept waiting for one exit when another one became free.
- An entity that repeats at its own station could block it forever.
- The utilisation of a shared pool could exceed 100% when units were still in use after the end of a shift.
- Failures of a station no longer change when a channel is added.
- Numbers could change in the last decimal place each time a project was saved and opened.
- Zero-length loops that never advance the clock stop the replication instead of hanging it.

## [0.1.0] - 2026-12-22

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

[0.1.0]: https://github.com/miguelserrac/FlowAxis/releases/tag/v0.1.0
