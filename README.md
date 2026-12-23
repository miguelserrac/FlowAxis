<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="104" alt="FlowAxis logo" />

# FlowAxis

**Visual discrete-event simulation, queueing theory and operational flows for Windows.**
A native desktop workspace to model, simulate, compare and optimize clinics, stores, factories, warehouses and any other system where things wait.

[![Build Windows installer](https://github.com/miguelserrac/FlowAxis/actions/workflows/build-windows.yml/badge.svg)](https://github.com/miguelserrac/FlowAxis/actions/workflows/build-windows.yml)
[![CI](https://github.com/miguelserrac/FlowAxis/actions/workflows/ci.yml/badge.svg)](https://github.com/miguelserrac/FlowAxis/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/miguelserrac/FlowAxis?display_name=tag&sort=semver)](https://github.com/miguelserrac/FlowAxis/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-254b73.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?logo=windows)

![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-stable-000000?logo=rust)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black)
![TypeScript](https://img.shields.io/badge/TypeScript-5-3178C6?logo=typescript&logoColor=white)

[**⬇ Download FlowAxis-Setup.exe**](https://github.com/miguelserrac/FlowAxis/releases/latest/download/FlowAxis-Setup.exe)

</div>

---

![FlowAxis Studio with a clinic running live and the bottleneck heat map](docs/screenshots/studio.png)

## Highlights

- **Draw the flow and watch it run.** Drag blocks to the canvas, connect them and press *Simulate*: entities move along the connections colored by category, queues fill up and stations show their load, from x1 to maximum speed.
- **A real simulation engine.** Discrete events in pure Rust, checked against the closed formulas of queueing theory. The state of a running model takes tens of kilobytes, and thirty replications of a week in a clinic finish in a fraction of a second.
- **Statistics you can defend.** Independent replications, automatic warm-up, 95% confidence intervals and as many replications as the precision you ask for, not a single lucky run.
- **It tells you when something is wrong.** Overloads are announced before simulating, circular waits stop the run and name the blocks, and whoever never got out is counted.
- **Why, not only where.** Bottlenecks are ranked with their root cause: saturation, variability, downstream blocking or a starving shared resource. One click clones the scenario with one more unit of capacity.
- **Honest comparisons.** Scenarios share their random numbers, so a difference comes from the change and not from chance, and only significant differences are highlighted.
- **Cost against waiting.** The optimizer explores capacities and draws the Pareto frontier of operating cost versus P95 wait or percentage out of SLA.
- **Analysis tools.** Sensitivity with a tornado chart, shift sizing for a service level, distribution fitting with goodness-of-fit tests and a queue calculator, all computed on your computer.
- **In plain language.** Every run ends with a short summary, and every indicator explains what it is and how to read it.
- **MCP server included.** Any client of the [Model Context Protocol](https://modelcontextprotocol.io) can inspect, edit and simulate the open project locally, with live changes on screen and one-click undo.
- **Yours and offline.** No account, no telemetry, no cloud. Projects are plain `.flowaxis` files, with autosave, recovery and a local version history.
- **Spanish and English**, dark and light themes and four accent colors, switched instantly.

## Modules

| Module | What it does |
| --- | --- |
| **Start** | Recent files with a thumbnail, template gallery by sector, your own templates and unsaved work to recover. |
| **Studio** | Diagram editor and live playback: blocks by category, frames and notes, alignment guides, map of the diagram, inspector with density previews, heat map and real-time indicators. Click an entity to follow it. |
| **Monte Carlo** | Replications in parallel: summary in plain language, indicators with 95% intervals, distributions, evolution over time and by month, wait by hour of arrival, load of each block and the bottleneck table. |
| **Compare A/B** | Two or more scenarios against a reference: paired significance, list of model differences, wait distributions and total system cost. |
| **Optimize** | Ranges for stations, pools and queues, budget, SLA and other limits at once, interactive Pareto frontier and *Save as Scenario*. |
| **Analysis** | Sensitivity (tornado, curve and two-variable map), shift sizing, data fitting and queue calculator. |
| **Resources & Shifts** | Shared pools and a weekly 7×24 grid, painted with the mouse, for shifts and hourly demand. |
| **Settings** | Language, theme, accent, number format, currency, real calendar with holidays, CPU threads and the MCP server. |

<table>
  <tr>
    <td><img src="docs/screenshots/monte-carlo.png" alt="Monte Carlo results with confidence intervals" /></td>
    <td><img src="docs/screenshots/optimize.png" alt="Pareto frontier of operating cost against P95 wait" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Monte Carlo: indicators, distribution and evolution over time</sub></td>
    <td align="center"><sub>Optimize: operating cost against P95 wait</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/compare.png" alt="Scenario comparison with paired significance" /></td>
    <td><img src="docs/screenshots/analysis.png" alt="Tornado chart of the parameters that change the mean wait the most" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Compare A/B: paired differences on common random numbers</sub></td>
    <td align="center"><sub>Analysis: which parameters matter most</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/start.png" alt="Start screen with templates and recent files" /></td>
    <td><img src="docs/screenshots/resources.png" alt="Weekly demand and shift editor" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Start: templates and recent projects</sub></td>
    <td align="center"><sub>Resources &amp; Shifts: weekly demand and capacity</sub></td>
  </tr>
</table>

Eight templates are ready to run: **clinic** (triage by priority and doctors shared between rooms), **supermarket** (till shifts, shortest queue and impatient customers), **factory** (finite buffers, breakdowns, set-ups and rework), **warehouse** (inbound and outbound flows competing for the same forklifts), **call centre** (agents with several skills and callers who hang up), **restaurant** (each party keeps its table from sitting down to paying), **appointments** (agenda, lateness and no-shows) and **assembly line** (parts that wait for each other). You can add your own.

### Import and export

- **Import** scenarios from another project, hourly demand, time samples and arrival logs. CSV files can use `,` or `;` and a decimal comma or point; a preview shows which rows are left out and why.
- **Export** a self-contained HTML report ready to print to PDF, tables as CSV, and the diagram and every chart as PNG or SVG.
- Files made with 0.1.0 open as always. The first time one of them is saved, the original is kept next to it as `.v1.bak`.

### Keyboard shortcuts

Every command is in the menus with its shortcut. <kbd>Ctrl</kbd>+<kbd>K</kbd> searches all of them, and <kbd>F1</kbd> shows the full list.

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> · <kbd>Ctrl</kbd>+<kbd>O</kbd> · <kbd>Ctrl</kbd>+<kbd>S</kbd> · <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> | New · Open · Save · Save as |
| <kbd>F5</kbd> · <kbd>F10</kbd> · <kbd>Shift</kbd>+<kbd>F5</kbd> · <kbd>Ctrl</kbd>+<kbd>G</kbd> | Play or pause · One step · Reset · Simulate until an instant |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> / <kbd>Ctrl</kbd>+<kbd>Y</kbd> | Undo / Redo, in every view |
| <kbd>Ctrl</kbd>+<kbd>D</kbd> · <kbd>Del</kbd> · <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>G</kbd> | Duplicate · Delete · Frame the selection |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> · <kbd>F</kbd> · <kbd>M</kbd> · <kbd>H</kbd> | Find a block · Fit to window · Map · Heat map |
| Wheel · <kbd>Space</kbd> or middle button + drag | Zoom · Pan |

## Mathematical model

| Element | Options |
| --- | --- |
| **Arrivals** | Poisson, renewal with any distribution, non-homogeneous Poisson with an hourly weekly profile (Lewis–Shedler thinning), appointments with lateness and no-shows, or a record of real instants; batches, categories, priorities and typed attributes. |
| **Distributions** | Deterministic, exponential, truncated normal, lognormal, Weibull, gamma, triangular, uniform and empirical. |
| **Queues** | FIFO, LIFO, priority and shortest processing time; finite or infinite; balking, blocking of the upstream station and reneging with random patience. |
| **Stations** | Parallel channels, weekly shifts, service time by category, set-up on category change, MTBF/MTTR failures, interruption by more urgent entities and shared resources with alternatives in order of preference. |
| **Resources across steps** | *Seize* and *Release* keep a bed, a table or a pallet during several blocks. |
| **Units** | *Batch* by quantity or time, *Separate* or copy, *Assembly* of one piece from each input, and *Assign* for categories, priorities, attributes and counters. |
| **Other blocks** | *Delay* without a capacity limit and *Gate* open by schedule. |
| **Routing** | Probabilistic, conditional on attributes, join the shortest queue, round robin and overflow. |
| **Calendar** | Weekly, or real dates with monthly seasonality, holidays and special days. |
| **Costs** | Fixed, idle and active cost per hour, cost per use, holding, abandonment, SLA penalty and revenue per entity. |

- **Reproducible.** Everything random comes from xoshiro256++ streams derived from the master seed and the replication. The same seed gives the same result with any number of threads.
- **Common random numbers.** Arrivals belong to each source and failures to each channel. Service, setup, patience and routing draws belong to the entity: they depend on the seed, the replication, its source, its arrival number, the block and the visit. The same entity therefore gets the same service time in two scenarios even if priorities, routes or capacities change the order of service. Comparisons use paired Student-t intervals.
- **It says when not to trust a figure.** Circular waits (deadlocks) stop the replication and name the blocks involved; the traffic equations warn about overloaded stations before simulating; queues that keep growing and entities that never finished are reported next to the results.
- **Bottleneck index.** Combines effective utilization ρ (40%), attributable share of waiting (25%), queue growth dLq/dt (20%) and upstream blocking (15%), with a discount when the origin is another node.
- **Bounded memory.** Percentiles come from logarithmic histograms with about 1% relative error, so memory does not grow with the number of simulated entities.

The test suite checks the engine against theory: M/M/1, M/M/c (Erlang C), M/D/1 and M/G/1 (Pollaczek–Khinchine), M/M/1/K, Erlang B, Erlang A, non-preemptive priorities (Cobham), Little's law on a network and the hourly rate of non-homogeneous arrivals. Hundreds of random models also check that no entity or resource unit is lost, that nobody waits for a free place and that every deadlock is found.

## MCP server

FlowAxis can act as a local **MCP server** so that any client that speaks the Model Context Protocol can work with the open project. It listens only on `127.0.0.1` and can be turned off in **Settings → MCP server**, which also copies ready-made JSON.

**Streamable HTTP** (FlowAxis open):

```json
{ "mcpServers": { "flowaxis": { "type": "http", "url": "http://127.0.0.1:7420/mcp" } } }
```

**stdio** (reaches the open window, or works on the last project when FlowAxis is closed):

```json
{ "mcpServers": { "flowaxis": { "command": "C:\\Users\\<you>\\AppData\\Local\\FlowAxis\\FlowAxis.exe", "args": ["--mcp-bridge"] } } }
```

| Tools | What they do |
| --- | --- |
| `get_model` · `validate_model` · `list_scenarios` | Read the graph, its problems and the scenarios with their latest indicators. |
| `select_scenario` · `clone_scenario` · `create_scenario_from_spec` · `delete_scenario` | Activate, copy, create or delete scenarios. |
| `upsert_node` · `delete_node` · `set_edge` · `delete_edge` · `apply_batch_edits` | Edit the model, its schedules and its notes. A batch is one transaction: if an edit fails, nothing changes. |
| `update_project_settings` | Name, currency, calendar and run configuration. |
| `run_monte_carlo` · `get_results_table` · `diagnose_bottlenecks` · `compare_scenarios` · `optimize_configuration` | Simulate, read the results as a table, explain, compare and optimize. |
| `analyze_sensitivity` · `size_shifts` · `fit_distribution` · `queue_calculator` · `check_queueing_theory` | Analysis tools. The data to fit travel in the request. |
| `control_live_playback` | Play, pause, step, reset, change the speed or simulate until an instant on screen. |
| `save_project` | Save the project in the path that it already has. |

Changes appear live in the workspace, highlighted, and **Undo MCP** reverts the last one. The Base scenario is locked: edits addressed to it go to a new variant. Arguments are typed and validated, and there is no code execution nor access to other files. See [SECURITY.md](SECURITY.md).

## Architecture

```mermaid
flowchart LR
    subgraph UI["frontend/ (React 19 + TypeScript)"]
        P[Panels and charts<br/>about 5 updates per second]
        C[Canvas 2D<br/>animation frames]
    end
    subgraph Shell["src-tauri/ (Tauri v2)"]
        K[Commands and events]
        S[(SQLite<br/>preferences, recent files, versions)]
    end
    subgraph Rust["crates/"]
        H[flowaxis-mcp<br/>shared project and MCP server]
        E[flowaxis-core<br/>simulation engine]
    end
    X[MCP client]

    P <--> K
    K -- compact live frames --> C
    K <--> H
    K --> S
    H --> E
    X -- 127.0.0.1 or stdio --> H
```

The engine never sends raw event lists to the interface: it publishes aggregated results and small live frames at about 30 per second. The canvas reads them from a mutable buffer, so animation does not re-render React.

```
FlowAxis/
├── crates/
│   ├── flowaxis-core/     simulation engine, statistics, analysis, reports, templates
│   └── flowaxis-mcp/      shared project state, MCP tools, HTTP endpoint, stdio bridge
├── src-tauri/             desktop shell, commands, files, preferences and versions
├── frontend/              workbench: start screen, studio canvas, panels, charts, translations
├── scripts/               version synchronization
└── .github/workflows/     CI and Windows installer
```

## Local development

Requirements: [Rust](https://rustup.rs) stable, Node.js 22 and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) of your system.

```bash
git clone https://github.com/miguelserrac/FlowAxis.git
cd FlowAxis
npm install          # also installs the frontend
npm run dev          # desktop app with hot reload
```

```bash
npm run build:web                                       # interface (needed once before the Rust tests)
cargo test --workspace                                  # engine, MCP server and local store
cargo clippy --workspace --all-targets -- -D warnings
npm run typecheck
npm test --prefix frontend                              # interface
npm run build                                           # installer in target/release/bundle/nsis
```

### Releases

Publishing a GitHub Release with a tag such as `v0.2.0` runs [`build-windows.yml`](.github/workflows/build-windows.yml), which sets that version in every manifest, tests, builds the installer and attaches `FlowAxis-Setup.exe`, `FlowAxis-<version>-x64-setup.exe` and `SHA256SUMS.txt` to the release.

The installer is not code-signed yet, so Windows SmartScreen may ask for confirmation (*More info → Run anyway*).

## License

[MIT](LICENSE) © 2026 Miguel Serra Cortés
