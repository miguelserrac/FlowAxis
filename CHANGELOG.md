# Changelog

All notable changes to FlowAxis are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-23

> **Numeric results change with respect to 0.1.0.** Random values now belong to each entity instead of to each station, so the same seed gives different figures (with the same statistical meaning). Results stored by 0.1.0 are shown as out of date until they are run again.

### Added
- **Menu bar** (File, Edit, View, Simulation, Tools and Help) that works entirely with the keyboard, with every shortcut in view, and a **command palette** (`Ctrl+K`). `Ctrl+F` finds a block.
- **Start screen** with recent files (thumbnail, search, pin, open folder, duplicate, remove; moved files are marked), a template gallery by sector, your own templates (save, rename, delete, import and export) and unsaved work to recover. Settings decide whether to start there or in the last project.
- **Autosave for each project**: work that was not saved is offered again after a crash, also when its file is opened.
- **Version history** on this computer: every save keeps a version, with an optional note, that can be compared and restored.
- **New blocks**: *Delay*; *Seize* and *Release*, which keep a bed, a table or a pallet across several steps; *Assign* (category, priority, attributes and counters); *Batch* and *Separate*; *Assembly*; and *Gate*, open by schedule. All of them take part in the deadlock detection.
- **Arrivals by appointment** (agenda, lateness and no-shows) and **from a record** of instants.
- Stations can **interrupt a service for a more urgent entity** and resume it later. Shared resources accept **alternatives** in order of preference. Every block accepts a **cost per use**.
- **Real calendar**: start date, monthly seasonality, holidays and special days, to simulate months or years.
- **Analysis** view, everything computed on this computer:
  - *Sensitivity*: tornado, curve and two-variable map over arrivals, times, capacities, patience, failures and routing, with common random numbers and a confidence interval for every difference.
  - *Shifts*: the units needed in each slot of the week to reach a service level, checked by simulating and applied as a new scenario.
  - *Data fitting*: parameters by maximum likelihood, Kolmogorov-Smirnov and Anderson-Darling tests, histogram and Q-Q plot. A distribution that a test rejects is never presented as a good fit.
  - *Queue calculator*: M/M/c, M/M/c/K, Erlang B, C and A, and M/G/1, checked against the simulation when the model meets their assumptions, and with the reasons when it does not.
- **Import** scenarios from another project, hourly demand, time samples and arrival logs with date and time. The CSV can use `,` or `;` and a decimal comma or point, with a preview and the reason why each row is left out.
- **Export** a self-contained report (HTML, ready to print to PDF) with the diagram, the assumptions, the indicators with their intervals, the charts, the bottlenecks and the comparison; the results as CSV; the diagram as SVG or PNG; and every chart as PNG, SVG or CSV.
- **Automatic warm-up** (MSER-5) and **replications until a requested precision**, with a maximum.
- Results in plain language, wait by hour of arrival, utilisation and queue of each block along the time, and evolution by month.
- The optimiser can also vary the places of a queue and meet several limits at once.
- Four more templates: call centre, restaurant, appointments and assembly line.
- Project properties, *Save a copy*, and a `.flowaxis` file dropped on the window opens it.
- **Organise large models**: frames with a title that move their blocks, notes, align and distribute, guides while dragging, and a map of the diagram.
- **Follow an entity** with a click during the live simulation: its state, attributes, times and route. *Simulate until* a day and hour (`Ctrl+G`), and a small trend in each block.
- A short explanation in each indicator, a quick guide, and a first tour that can be skipped.
- **MCP**: 9 more tools (25 in total) to delete a scenario, change the project settings, fit a distribution to the data sent, analyse the sensitivity, size the shifts, use the queue calculator and its check against the simulation, read the results as a table, and save the project in the path it already has. Every change can be undone.
- The left panel shows the blocks by category with a search box and an outline of the model.

### Changed
- Project files use `schema_version: 2`. Files of 0.1.0 open as always, and a `.v1.bak` copy of the original is kept the first time they are saved.
- Warnings and errors say what happens, in which block, and how to fix it.
- Long diagrams open at a size that can be read.
- The engine does more work for each event. Measured on the four original templates with the same number of cores, it goes between 8% slower and 2% faster than 0.1.0 with one thread, and between 3% and 13% slower with four; each replication takes 18 to 37 KiB more.
- Templates live in the start screen and always create a new untitled project.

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
- An entity at the head of a queue could overtake forever those already waiting outside the next block.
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
