# Quarry

**A PostgreSQL client that makes prod hard to break by accident.**

Quarry is a cross-platform (macOS / Windows / Linux) desktop database client inspired by DataGrip. Its
first target is PostgreSQL. It does what you expect from a database tool (console, schema tree, ER
diagram, export, grid editing) and is built around one question:
*"Does the user know they are on prod, and can they write by mistake?"*

![Quarry: a read-only console on a prod connection](docs/images/quarry.png)

> Status: in active development, not yet packaged or signed. See [docs/roadmap.md](docs/roadmap.md).

## Why Quarry

- **Every connection has an environment:** `local`, `dev`, `staging` or `prod`. The color, badge, top
  strip and status bar make the environment visible on every screen.
- **Prod opens read-only.** Writing needs a reason, the database name typed out, and a limited window of
  5/10/30 minutes. Every write is recorded in the audit log.
- **Protection is not a single layer:** UI warnings, an in-app SQL classifier (`pg_query`, fail-closed)
  and a PostgreSQL `BEGIN READ ONLY` transaction all apply ([ADR-0004](docs/adr/0004-ortam-etiketleri-ve-read-only-koruma.md)).
- **Passwords are stored in the OS keychain.** They are never written to disk in plain text.

## Features

**Connections and safety**
- Nested connection groups, a group view and an environment view
- SSH tunnel through a group's bastion (system `ssh -W`, no local port opened)
- TLS required for remote hosts; a custom CA per connection
- Write unlock, an estimated affected-row count (`EXPLAIN`) and a JSONL audit log

**Daily work**
- SQL console: tabs, CodeMirror 6, run the statement under the cursor with ⌘↵, cancel, error location
- Virtualized result grid, paging, column resizing, copy
- Grid editing: cell edit, row add and delete, shown as an SQL preview, in a single transaction
- Schema tree and search; structure tab (columns, indexes, constraints, FKs, triggers) and generated DDL
- ER diagram (automatic layout with `elkjs`)
- Query history (masked on prod), saved and parameterized (`:name`) queries
- Command palette (⌘K)
- Export: CSV, TSV, JSON, Markdown, SQL INSERT, XLSX; loaded rows or all rows

**Health (Insights)**
- XID / multixact wraparound risk, autovacuum and table maintenance, running vacuums, sessions holding
  back vacuum. Statistics views only, no locks taken.

## Roadmap

| Phase | Contents | Status |
|---|---|---|
| 1. Core | Connections, keychain, schema tree, console, grid, read-only protection, theme | ✅ |
| 2. Daily work | Editing, DDL, history, saved queries, ⌘K, export, SSH, custom CA, Health core | ✅ (mTLS missing) |
| 3. Smart features | Context-aware autocomplete, visual EXPLAIN, ✅ ER diagram, cross-environment schema diff | In progress |
| 4. Performance insights | Active sessions, locks, cancel / kill, index health, replication, `pg_stat_statements`, bloat | Planned |
| 5. Dashboards | Charts from results, dashboards from saved queries (always read-only) | Planned |
| Last | Code signing and distribution (macOS / Windows), Touch ID / Windows Hello | Planned |

Details and the current state: [docs/roadmap.md](docs/roadmap.md).

## Getting started

Requirements: Node.js 22+, Rust (stable, edition 2024) and the
[Tauri 2 system requirements](https://v2.tauri.app/start/prerequisites/).

```bash
npm install
npm run dev          # UI in the browser with a mock backend: http://localhost:1420
npm run tauri dev    # native app (cargo must be on PATH)
```

`npm run dev` needs no database or Rust. The UI runs against a mock backend, which is the fastest way to
work on the interface.

## Tests and checks

```bash
npm run typecheck && npm test
cd src-tauri && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```

Some Rust tests need a real PostgreSQL and are skipped without one. Use a **throwaway** server for
them, never one with data you care about:

```bash
QUARRY_TEST_PG=postgres://postgres:<password>@localhost:55432/postgres cargo test
```

## Project layout

```
src/              React + TypeScript frontend (features/, safety/, api/ = Tauri or mock)
src-tauri/        Rust backend: connections, query execution, classifier, keychain, audit
docs/adr/         Architecture decision records (ADRs)
docs/design/      Design mockups
docs/roadmap.md   Phases, current state and next steps
```

The frontend never connects to the database directly; everything goes through Tauri commands.

## Contributing

- **The UI is in English** and its strings come from the [i18n catalog](src/i18n/en.json). Code,
  identifiers and commit messages are in English. ADRs and documents in `docs/` are in Turkish.
- **Every decision is recorded as an ADR.** For a decision that affects the architecture, a dependency,
  safety behavior, a data format or a UX principle, copy `docs/adr/0000-template.md`, give it the next
  number and update the [index](docs/adr/README.md). ADRs are never deleted; a new ADR supersedes an
  old one.
- **Safety changes need extra review.** Changes to read-only enforcement, the SQL classifier, write
  confirmations, environment labels or credential handling go through the `db-safety-reviewer` agent
  ([.claude/agents/](.claude/agents/)).
- Fill in the "Status" section at the top of [docs/roadmap.md](docs/roadmap.md) at the end of your work.
- Project rules for Claude Code: [CLAUDE.md](CLAUDE.md).

## License

No license yet; the repository is private and all rights are reserved.
