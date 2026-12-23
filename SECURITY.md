# Security policy

FlowAxis is a local desktop application. This document describes what is in
scope, how the application protects your data, and how to report a problem.

## Supported versions

Security fixes are made on the latest release and on `main`. Please update to
the newest version before reporting.

## Scope and design

| Area | How it works |
| --- | --- |
| **Network** | FlowAxis makes no outgoing connections: no telemetry, no accounts and no external services. *Check for updates* only opens the releases page in your browser, when you ask for it. The only open port is the local MCP server. The installer downloads the Microsoft WebView2 runtime when Windows does not have it. |
| **MCP server** | Listens strictly on `127.0.0.1` and can be turned off in Settings. Requests with a foreign `Host` header and requests sent by web pages (`Origin`) are rejected. Any local program of your user can reach it, as with any loopback service. |
| **MCP tools** | Typed and validated: there is **no arbitrary code execution**, no shell and no access to other files. `save_project` writes only to the path that the project already has, never to one sent by the client. Batches of edits are atomic, the locked Base scenario is never modified (edits go to a variant) and every change can be undone. |
| **Models** | A `.flowaxis` project is plain JSON data. Routing conditions are structured comparisons, never scripts. Files are checked before they are opened and written atomically. Imported CSV files are read as text and limited in size. |
| **Simulation limits** | Runs have bounded memory and can be cancelled; unstable or deadlocked models stop with an explicit warning instead of exhausting the computer. |
| **Data at rest** | Preferences, recent files, your templates, the version history and the copies for recovery live in your user profile (`%APPDATA%\com.miguelserrac.flowaxis`). |
| **Installer** | Built by GitHub Actions from the tagged source. Each release includes `SHA256SUMS.txt`. The installer is not code-signed yet. |

Out of scope: vulnerabilities that require an attacker who already controls
your user account or machine, and decisions taken from the results of a model.

## Reporting a vulnerability

Please report privately by e-mail to **miseco.usa@gmail.com** with the subject
`FlowAxis security`. Include the version, the operating system, steps to
reproduce and the impact you expect. Do not open a public issue for an
unpatched vulnerability.

You can expect an acknowledgement within a few days. Once a fix is available,
it is published in a release and noted in the [changelog](CHANGELOG.md).
