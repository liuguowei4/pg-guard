# PG Guard

[简体中文](README.zh-CN.md) · MIT · v0.1

A local-first PostgreSQL desktop client with **production guardrails** and **SQL Diff previews**. No cloud account, telemetry or background database connections on startup. The workbench uses a native Tauri window, a small React UI and PostgreSQL's own text representations.

## First query

Without a server, edit the sample on the welcome screen and click **Check SQL**. The same Rust parser used by the workbench checks it offline. This check never submits SQL or saves it in history.

1. Choose **New connection**. Enter the host, database and user. Optionally enter a group and password. Use **Test** before saving. Enable **Require TLS** for remote connections. It requires a trusted certificate for the specified host.
2. Select a connection and run the initial query with **Ctrl/Cmd + Enter**. Select text first to run only that SQL. Open **History** to reload a query without executing it. Use **Cancel** to request PostgreSQL cancellation.
3. Filter the explorer by schema, name or index parent. Open a table or view to browse its rows. Open an index to see its definition. Copy the loaded rows as CSV or JSON.
4. Double-click a writable cell, edit its text or select SQL NULL, then choose **Stage change**. **Review SQL** shows the original and proposed values and the generated UPDATE statements. Only **Confirm & commit** writes changes. Discard drafts to switch connections or queries without writing.

For a quick trial, run the following **in a disposable local database**, refresh the explorer and open `public.pg_guard_demo`.

```sql
CREATE TABLE public.pg_guard_demo (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  label text NOT NULL,
  details jsonb
);
INSERT INTO public.pg_guard_demo (label, details)
VALUES ('First draft', '{"reviewed":false}'), ('Second draft', NULL);
```

## Production behavior

| Environment | SQL guard | Read-only | History on open |
| --- | --- | --- | --- |
| Local | On by default | Optional | On |
| Staging | On by default | Optional | On |
| Prod | Required | On by default | Off |

- Saving a new Prod target, changing its endpoint, or switching into Prod forces read-only mode. Edit the saved profile to explicitly enable writes. The Rust side enforces the saved profile. Read-only accepts one supported read statement, verifies it with PostgreSQL and runs it inside a [read-only transaction](https://www.postgresql.org/docs/current/sql-set-transaction.html).
- The parser checks each statement, including nested writes. Unfiltered UPDATE and DELETE, obvious unconditional predicates, DROP, TRUNCATE, ALTER TABLE and unrecognized SQL prompt for review when guarded. A single-use confirmation expires in five minutes and is bound to the exact profile and operation. Read-only cannot be overridden by confirmation.
- **Manual SQL can change data immediately.** The Diff workflow covers grid edits. A filtered write in the SQL editor may run without a prompt. Dynamic SQL, extensions, functions, triggers and arbitrary predicates can have effects the parser cannot predict. Use least-privilege database roles and maintain backups.
- Results from arbitrary SQL, views, and tables without a supported primary key are read-only grids. Ordinary tables without inheritance children support single or composite keys. Generated, identity, key and non-writable columns are protected. The server rechecks the key, writable columns and old values of modified cells. It binds parameters and requires exactly one row per UPDATE. A conflict rolls back the batch. Verify database state before retrying an interrupted commit or unconfirmed cancellation.

## Data on this device

SQLite stores connection metadata and the latest 100 history entries per profile in the local app data directory for `dev.pgguard.desktop` (Windows `%LOCALAPPDATA%\dev.pgguard.desktop\pg-guard.sqlite3`).

**History** uses one session switch for **SQL editor** and **Draft Diff**. Each confirmed draft execution saves the reviewed SQL as one entry for the entire transaction, with duration and success or failure. Previews, discarded drafts, cancelled queries and rejected confirmations do not add entries. Earlier history keeps its **SQL editor** label. Selecting an entry loads it into the editor without running it. Running it there follows the manual SQL rules.

SQL history is **plain text** and may include old and new cell values. Statements over 64 KiB and SQL containing common secret markers are skipped. These checks cannot detect every sensitive value. Turn off recording for the session or clear saved entries under **History**. Changing a connection's target or environment or deleting it clears its history. Unsaved drafts stay in memory and are discarded on close.

Connection passwords go to Windows Credential Manager with [local-machine persistence](https://learn.microsoft.com/en-us/windows/win32/api/wincred/ns-wincred-credentialw), macOS Keychain or Linux Secret Service. There is no plaintext fallback. Changing host, port, database, user or TLS requires clearing or replacing a saved password. PG Guard does not export credentials to the renderer. OS-level backups and sync settings are managed by the operating system.

### SQL editor

**Ctrl/Cmd + Enter** follows the toolbar. With no selection, **Run SQL** submits the whole editor. With a selection, **Run selection** submits only the highlighted text, even if it is part of a statement. A whitespace-only selection does nothing. Guard checks, confirmation, statement numbers and history all refer to the submitted SQL. Check the selection carefully, especially the WHERE clause.

The editor highlights PostgreSQL keywords, common functions and types. Suggestions use the current connection's Explorer data for schemas, tables and views. Refresh Explorer after schema changes. Completion makes no network requests. Suggestions appear as you type, or press **Ctrl + Space**. Use **↑/↓** to choose, **Tab** or a click to accept, and **Esc** to dismiss. **Enter** accepts a suggestion only after you explicitly open the list or navigate it.

### Running multiple statements

Each batch goes to PostgreSQL in one request. **Results** lists completed statements in order with their affected or returned row counts. The last result opens first. Select a statement with a click or the up and down arrow keys to inspect its grid or execution plan. CSV and JSON copy only the selected result's loaded rows, preserving NULL and excluding drafts. When history is enabled, each eligible batch adds one **SQL editor** entry containing all submitted statements.

When PostgreSQL reports a statement error, **Results** selects the **Failed** entry and shows the original SQL and server error. Earlier results remain available. Their counts reflect work before the error, and changes may have rolled back.

Statements that never ran appear as **Skipped** in their original order. Select one to see its SQL and which statement stopped the batch. A syntax error can prevent even earlier statements from running. If PG Guard cannot reliably locate the failure, it displays a batch error and keeps only confirmed results.

Each run opens a fresh session, so finish explicit transactions in the same batch. Temporary tables, session settings and open transactions do not persist across runs.

Each result displays up to 5,000 rows. All results in one batch share a display budget of about 8 MiB. Larger queries may still run to completion. Use LIMIT to bound server work.

## Development

Install Node.js 22.12+, current stable Rust (1.89+ for file locking) and the [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/). On Windows, use the MSVC toolchain with Desktop development with C++, the Windows SDK and WebView2. Linux also needs Secret Service, D-Bus and OpenSSL development libraries. Target PostgreSQL 12+ for table editing. Windows x64 is the primary validation platform.

```sh
npm ci
npm run tauri dev
```

Use `npm run tauri build -- --no-bundle` to build a standalone executable or `npm run tauri build` for native installers. `npm run dev` alone serves a UI preview with no database access.

### Checks

```sh
npm test
npm run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

The UI tests exercise result tabs, selection, completion and guard confirmation. On Windows, run the integration tests with PostgreSQL's `initdb.exe` and `pg_ctl.exe` on PATH, or pass the directory with `-PgBin`.

```powershell
.\scripts\test-postgres.ps1
```

The script starts a disposable cluster on a random loopback port, runs the tests and removes the cluster. The tests use temporary OS credentials and an in-memory history database. They cover an eight-statement batch that succeeds or fails at each position, retained results, skipped SQL, permission errors, and one history entry per recorded batch.

For an existing **disposable** cluster on 127.0.0.1, set `PG_GUARD_TEST_PORT` and optionally `PG_GUARD_TEST_PASSWORD` for the postgres database and role, then run `cargo test --workspace --locked -- --ignored`. Set `PG_GUARD_TEST_DATABASE` to override the database for the desktop IPC test only. Never use production credentials or a shared database for the tests.

### Layout

- `src-tauri/` starts the window, opens SQLite, registers IPC and owns cancellation state.
- `crates/pg-core/src/` separates profiles and history (`storage`), OS credentials (`vault`), PostgreSQL sessions and catalog access (`postgres`), AST analysis (`guard`), confirmations (`policy`) and SQL generation and transactions (`diff`).
- `src/api/` contains the typed IPC client. `src/features/` separates connections, explorer, SQL editor and virtualized results. Future SSH connections belong at the session boundary, JSONB editors in the grid, and lock diagnostics in dedicated catalog queries.

Distributed under the [MIT license](LICENSE).
