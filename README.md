<div align="center">

<img src="docs/images/logo.svg" width="96" alt="Quarry logo">

# Quarry

**A database client that makes prod hard to break by accident.**

<p>
  <img alt="Status" src="https://img.shields.io/badge/status-active%20development-f59e0b?style=flat-square">
  <img alt="Platforms" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b?style=flat-square">
  <img alt="PostgreSQL" src="https://img.shields.io/badge/PostgreSQL-supported-4169E1?style=flat-square&logo=postgresql&logoColor=white">
  <img alt="MySQL" src="https://img.shields.io/badge/MySQL%20%2F%20MariaDB-next-4479A1?style=flat-square&logo=mysql&logoColor=white">
  <img alt="MongoDB" src="https://img.shields.io/badge/MongoDB-planned-47A248?style=flat-square&logo=mongodb&logoColor=white">
  <img alt="License" src="https://img.shields.io/badge/license-private-lightgrey?style=flat-square">
</p>
<p>
  <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-000000?style=flat-square&logo=rust&logoColor=white">
  <img alt="React" src="https://img.shields.io/badge/React-19-61DAFB?style=flat-square&logo=react&logoColor=black">
  <img alt="TypeScript" src="https://img.shields.io/badge/TypeScript-strict-3178C6?style=flat-square&logo=typescript&logoColor=white">
  <img alt="Vite" src="https://img.shields.io/badge/Vite-8-646CFF?style=flat-square&logo=vite&logoColor=white">
</p>

[Why](#️-why-quarry) · [Features](#-features) · [Roadmap](#️-roadmap) · [Getting started](#-getting-started) · [Contributing](#-contributing)

<img src="docs/images/quarry.png" alt="Quarry: a read-only console on a prod connection" width="100%">

</div>

<br>

## 📊 At a glance

<table>
  <tr>
    <td align="center" width="20%"><h3>4</h3>environment levels<br><sub>local · dev · staging · prod</sub></td>
    <td align="center" width="20%"><h3>3</h3>protection layers<br><sub>UI · classifier · READ ONLY tx</sub></td>
    <td align="center" width="20%"><h3>6</h3>export formats<br><sub>CSV · TSV · JSON · MD · SQL · XLSX</sub></td>
    <td align="center" width="20%"><h3>210</h3>tests<br><sub>123 Rust · 87 frontend</sub></td>
    <td align="center" width="20%"><h3>31</h3>ADRs<br><sub>every decision recorded</sub></td>
  </tr>
</table>

## 🛡️ Why Quarry

Most database clients make prod look exactly like dev. Quarry is built around one question:
***"Does the user know they are on prod, and can they write by mistake?"***

```mermaid
flowchart LR
    Q["SQL from the console"] --> U["🖥️ UI<br/>prod strip, badge, colors"]
    U --> C["🧠 Classifier<br/>pg_query, fail-closed"]
    C --> T["🔒 PostgreSQL<br/>BEGIN READ ONLY"]
    T --> DB[("prod")]
    W["✍️ Write unlock<br/>reason + DB name + 5/10/30 min"] -. "only path to write" .-> T
    T -. "every write" .-> A["📜 Audit log"]
```

| Principle | What it means |
|---|---|
| 🏷️ **Every connection has an environment** | The color, badge, top strip and status bar show it on every screen. |
| 🔒 **Prod opens read-only** | Writing needs a reason, the database name typed out and a 5/10/30 minute window. |
| 🧱 **Protection is not a single layer** | The UI, the SQL classifier and a PostgreSQL `READ ONLY` transaction all apply ([ADR-0004](docs/adr/0004-ortam-etiketleri-ve-read-only-koruma.md)). |
| 🔑 **No plain-text passwords** | Passwords live in the OS keychain, never on disk. |

## ✨ Features

<table>
  <tr>
    <td width="33%" valign="top">
      <h4>🔌 Connections</h4>
      <ul>
        <li>Nested groups, group and environment views</li>
        <li>SSH tunnel through a bastion (<code>ssh -W</code>, no local port)</li>
        <li>TLS required for remote hosts</li>
        <li>Custom CA per connection</li>
      </ul>
    </td>
    <td width="33%" valign="top">
      <h4>⌨️ SQL console</h4>
      <ul>
        <li>Tabs, CodeMirror 6, run the statement under the cursor with <kbd>⌘</kbd><kbd>↵</kbd></li>
        <li>Cancel, error location marking</li>
        <li>Virtualized result grid with paging</li>
        <li>Command palette <kbd>⌘</kbd><kbd>K</kbd></li>
      </ul>
    </td>
    <td width="33%" valign="top">
      <h4>✏️ Grid editing</h4>
      <ul>
        <li>Edit cells, add and delete rows</li>
        <li>SQL preview before anything runs</li>
        <li>One transaction, each statement hits exactly one row</li>
        <li>Estimated affected rows (<code>EXPLAIN</code>)</li>
      </ul>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h4>🌳 Schema</h4>
      <ul>
        <li>Schema tree with search</li>
        <li>Structure tab: columns, indexes, constraints, FKs, triggers</li>
        <li>Generated DDL</li>
        <li>ER diagram with automatic layout</li>
      </ul>
    </td>
    <td valign="top">
      <h4>🗂️ History &amp; saved queries</h4>
      <ul>
        <li>Query history, masked on staging and prod</li>
        <li>Saved queries in folders</li>
        <li>Parameters with <code>:name</code></li>
        <li>Audit log viewer</li>
      </ul>
    </td>
    <td valign="top">
      <h4>📤 Export</h4>
      <ul>
        <li>CSV, TSV, JSON, Markdown, SQL INSERT, XLSX</li>
        <li>Loaded rows or all rows</li>
        <li>Native save dialog, files written <code>0600</code></li>
      </ul>
    </td>
  </tr>
  <tr>
    <td colspan="3" valign="top">
      <h4>🩺 Health</h4>
      XID / multixact wraparound risk · autovacuum and table maintenance · running vacuums · sessions holding
      back vacuum. Statistics views only, no locks taken.
    </td>
  </tr>
</table>

## 🗺️ Roadmap

| Phase | Contents | Progress |
|---|---|---|
| **1 · Core** | Connections, keychain, schema tree, console, grid, read-only protection, theme | ![](https://img.shields.io/badge/-done-22c55e?style=flat-square) |
| **2 · Daily work** | Editing, DDL, history, saved queries, ⌘K, export, SSH, custom CA, Health core | ![](https://img.shields.io/badge/-done%20(mTLS%20left)-22c55e?style=flat-square) |
| **M · Multi-database** | Driver abstraction, then MySQL / MariaDB, then MongoDB; Elasticsearch, Cassandra later ([ADR-0032](docs/adr/0032-coklu-veritabani.md)) | ![](https://img.shields.io/badge/-next-3b82f6?style=flat-square) |
| **3 · Smart features** | Context-aware autocomplete, visual EXPLAIN, ✅ ER diagram, cross-environment schema diff | ![](https://img.shields.io/badge/-in%20progress-f59e0b?style=flat-square) |
| **4 · Performance insights** | Active sessions, locks, cancel / kill, index health, replication, `pg_stat_statements`, bloat | ![](https://img.shields.io/badge/-planned-94a3b8?style=flat-square) |
| **5 · Dashboards** | Charts from results, dashboards from saved queries, always read-only | ![](https://img.shields.io/badge/-planned-94a3b8?style=flat-square) |
| **Last · Distribution** | Code signing (macOS / Windows), Touch ID / Windows Hello for unlock | ![](https://img.shields.io/badge/-planned-94a3b8?style=flat-square) |

Details and current state: [docs/roadmap.md](docs/roadmap.md).

## 🚀 Getting started

**Requirements:** Node.js 22+, Rust (stable, edition 2024) and the
[Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/).

```bash
npm install
npm run dev          # UI in the browser with a mock backend: http://localhost:1420
npm run tauri dev    # native app (cargo must be on PATH)
```

> [!TIP]
> `npm run dev` needs no database and no Rust. The UI runs against a mock backend: the fastest way to
> work on the interface.

<details>
<summary><b>🧪 Tests and checks</b></summary>

```bash
npm run typecheck && npm test
cd src-tauri && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```

Some Rust tests need a real PostgreSQL and are skipped without one.

> [!WARNING]
> Point them at a **throwaway** server only. The tests create and drop schemas.

```bash
QUARRY_TEST_PG=postgres://postgres:<password>@localhost:55432/postgres cargo test
```

</details>

<details>
<summary><b>📁 Project layout</b></summary>

```
src/              React + TypeScript frontend (features/, safety/, api/ = Tauri or mock)
src-tauri/        Rust backend: connections, query execution, classifier, keychain, audit
docs/adr/         Architecture decision records (ADRs)
docs/design/      Design mockups
docs/roadmap.md   Phases, current state and next steps
```

The frontend never connects to the database directly; everything goes through Tauri commands.

</details>

## 🤝 Contributing

| Topic | Rule |
|---|---|
| 🌐 **Language** | The UI is in English, with strings in the [i18n catalog](src/i18n/en.json). Code, identifiers and commit messages are in English; ADRs and documents in `docs/` are in Turkish. |
| 📝 **Every decision is an ADR** | For a decision that affects architecture, a dependency, safety behavior, a data format or a UX principle, copy `docs/adr/0000-template.md`, take the next number and update the [index](docs/adr/README.md). ADRs are never deleted; a new one supersedes an old one. |
| 🛡️ **Safety changes need extra review** | Changes to read-only enforcement, the SQL classifier, write confirmations, environment labels or credential handling go through the `db-safety-reviewer` agent in [.claude/agents/](.claude/agents/). |
| 🧭 **Leave the roadmap current** | Update the "Status" section at the top of [docs/roadmap.md](docs/roadmap.md) at the end of your work. |
| 🤖 **Claude Code** | Project rules are in [CLAUDE.md](CLAUDE.md). |

## 📄 License

No license yet. The repository is private and all rights are reserved.
