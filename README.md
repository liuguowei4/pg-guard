<h1 align="center">
  <img src="docs/images/pg-guard-social-preview.png" width="100%" alt="PG Guard — Local-first PostgreSQL desktop client with SQL guardrails and Draft Diff">
</h1>

<p align="center">
  <a href="https://github.com/liuguowei4/pg-guard/actions/workflows/regression.yml"><img src="https://github.com/liuguowei4/pg-guard/actions/workflows/regression.yml/badge.svg?branch=main" alt="Windows regression tests" align="middle"></a>
  &nbsp; <a href="https://github.com/liuguowei4/pg-guard/actions/workflows/links.yml"><img src="https://github.com/liuguowei4/pg-guard/actions/workflows/links.yml/badge.svg?branch=main" alt="Check demos and downloads" align="middle"></a>
</p>

<p align="center">
  <strong><a href="https://liuguowei4.github.io/pg-guard/">Official website</a></strong>
  &nbsp; · &nbsp; <a href="LICENSE">MIT license</a>
  &nbsp; · &nbsp; <strong>English</strong> / <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  PG Guard is a local-first PostgreSQL desktop client. No cloud account or telemetry.<br>
  Prod starts read-only. <a href="#sql-guard">SQL guard</a> flags risky statements. <a href="#draft-diff">Draft Diff</a> previews edits and SQL before commit.<br>
  New in v0.5.0 · <a href="#session-activity-and-write-impact">Session monitoring, lock chains, transaction alerts and row count comparisons</a>.<br>
  Watch <a href="#explore-a-schema">schema inspection</a> and <a href="#column-completion">SQL column completion</a> in action.
</p>

<p align="center">
  <strong><a href="https://github.com/liuguowei4/pg-guard/releases/download/v0.5.0/PG-Guard-0.5.0-windows-x64.zip">Download for Windows x64 (ZIP)</a></strong>
  &nbsp; · &nbsp; <a href="https://github.com/liuguowei4/pg-guard/releases/download/v0.5.0/PG-Guard-0.5.0-windows-x64.zip.sha256">SHA256 checksum</a>
  &nbsp; · &nbsp; <a href="https://github.com/liuguowei4/pg-guard/releases/tag/v0.5.0">v0.5.0 pre-release notes</a>
</p>

<details>
<summary>Windows setup and verification</summary>

This unsigned preview requires the Microsoft Edge WebView2 Runtime. Download the ZIP and its checksum, then open PowerShell in the download folder.

```powershell
Get-FileHash .\PG-Guard-0.5.0-windows-x64.zip -Algorithm SHA256
```

Compare the hash with the value in the `.sha256` file, ignoring letter case. If they match, extract the ZIP and run `pg-guard.exe`.

</details>

## SQL guard

Suppose you want to change the price of **one product**. The filter `product_id = 1` applies only to the first `SELECT`. The `UPDATE` inside `EXPLAIN` has no `WHERE` and targets every product.

Click **Run SQL** on a guarded Local connection. PG Guard flags only **statement 2**. Review the connection and full batch, then choose **Cancel** before either statement runs.

![PG Guard pauses a two-statement batch, flags the unfiltered UPDATE in statement 2 and returns to the editor on Cancel](docs/images/sql-guard.gif)

<details>
<summary>View the warning as a screenshot</summary>

![PG Guard on Windows flags only statement 2 in a Local batch because UPDATE has no WHERE clause](docs/images/sql-review.jpg)

</details>

**Try it without a database.** Paste the example into the welcome screen and click **Check SQL**. The offline check uses the workbench parser and saves nothing to History.

```sql
SELECT product_id, product_name, unit_price
FROM public.products
WHERE product_id = 1;

EXPLAIN UPDATE public.products
SET unit_price = 34.90;
```

Plain `EXPLAIN` requests a plan. PG Guard still inspects the nested write. Leave out `ANALYZE`, which would execute the update.

## Draft Diff

Open `public.products` from **Explorer**. Double-click `unit_price` for product 1 (Notebook), change `39.90` to `34.90` and choose **Stage change**. The highlighted cell is a local draft. Choose **Review SQL (1)** to check both prices and the generated SQL.

![Editing the Notebook price, reviewing the Draft Diff and committing one row. The refreshed grid shows 34.90.](docs/images/draft-diff.gif)

<details>
<summary>View screenshots of the staged cell and SQL preview</summary>

![Explorer with public.products open and a single highlighted price awaiting Review SQL](docs/images/staged-edit.jpg)

![Draft Diff shows the price change from 39.90 to 34.90 and an UPDATE checking product ID 1 and the original price](docs/images/draft-diff.jpg)

</details>

The generated `UPDATE` checks both the primary key and the original price. If someone else has changed that price, the update no longer matches. If any update affects zero rows or more than one row, PG Guard rolls back the entire batch.

- In this Local example, **Confirm & commit** applies all staged edits in one transaction. Edits to multiple cells in the same row share one `UPDATE`. The grid refreshes with the new price and shows `1 row committed`.
- **Back to drafts** keeps the edit. Choose **Discard all** to abandon it without writing to PostgreSQL or History.

## Try it locally

1. Choose **New connection** and enter the host, database and user. Use **Test** before saving. For a remote connection, enable **Require TLS** and use a certificate trusted for that host.
2. Choose a **Local** connection to an empty, disposable database. Run the following setup once with **Ctrl/Cmd + Enter**. It creates a table and inserts two sample rows.
3. Refresh **Explorer** and open **public → Tables → products**. Follow the [Draft Diff example](#draft-diff) above. Grids returned by a hand-written query are read-only.

```sql
CREATE TABLE public.products (
  product_id integer PRIMARY KEY,
  product_name text NOT NULL,
  unit_price numeric(10, 2) NOT NULL,
  stock integer NOT NULL
);

INSERT INTO public.products (product_id, product_name, unit_price, stock)
VALUES (1, 'Notebook', 39.90, 86), (2, 'Travel mug', 89.00, 24);
```

Use **Cancel** to request query cancellation. Open **History** to load a previous batch without running it.

## Explore a schema

Filter **Explorer** by schema, object name or index parent. Click a table or view name to browse rows. Click the arrow beside it to inspect its structure without loading rows or replacing the current results.

**Follow a foreign key.** With the products grid open, expand `public.orders` and click `amount` to see its type and nullability. Review **Indexes**, then filter **Constraints** by `foreign` to find the link from `orders.product_id` to `products.product_id`.

![PG Guard expands the orders table, inspects the amount column and indexes, and filters constraints to reveal the products foreign key](docs/images/schema-explorer.gif)

[View the column details as a still image](docs/images/schema-explorer.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=schema#demos)

<details>
<summary>Create the orders table from the recording</summary>

After [creating the sample products table](#try-it-locally), run this once in the same disposable database and refresh **Explorer**. No order rows are required.

```sql
CREATE TABLE public.orders (
  order_id integer PRIMARY KEY,
  customer_name text NOT NULL,
  status text NOT NULL CHECK (status IN ('pending', 'paid', 'shipped', 'delivered', 'cancelled', 'archived')),
  amount numeric(12, 2) NOT NULL CHECK (amount >= 0),
  note text,
  product_id integer NOT NULL REFERENCES public.products(product_id),
  quantity integer NOT NULL CHECK (quantity > 0),
  ordered_at timestamp NOT NULL,
  metadata jsonb NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX orders_status_time_idx ON public.orders (status, ordered_at DESC);
CREATE INDEX orders_product_idx ON public.orders (product_id);
```

</details>

- **Columns** shows PostgreSQL types and marks primary key columns with a key. Open a column to check nullability, defaults, identity or generated expressions and comments. The primary key summary preserves the declared column order.
- **Indexes** shows the access method, uniqueness and complete index definition, including expressions, included columns and predicates.
- **Constraints** shows primary keys, foreign key targets, unique and check constraints. Invalid indexes and unvalidated constraints are flagged.

Click the structure icon to the right of a table or view to open the full inspector. Filter the current section, copy quoted names or definitions and use **Refresh structure** after a schema change. Metadata is fetched on demand in a read-only transaction and kept in memory until you refresh Explorer or switch connections. Inspecting structure adds nothing to History.

## Session activity and write impact

Before committing, check which sessions are waiting on your transaction and how many rows each statement affected. These four v0.5.0 recordings use a local PostgreSQL sample database. Waiting periods are shortened.

[Sessions](#sessions) · [Lock chains](#locks) · [Transaction alerts](#risk) · [Row counts](#comparison)

<a id="sessions"></a>

### Monitor database sessions

Open **Activity** in the connection bar, even while a query runs. In the demo, **Slow ≥ 3s** narrows five sessions to three active queries. Search for `Sales` to isolate **Sales report**, then turn on **Auto-refresh · 5s** to watch the query duration change. You can also filter by PID, user or wait event, or select transactions open for at least 60 seconds.

![Filter five sessions to three slow queries, search for Sales and watch the query duration refresh](docs/images/session-monitor.gif)

[View a still image](docs/images/session-monitor.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=sessions#demos)

Activity starts with one read-only snapshot of up to 500 other sessions in the current database. **Show SQL snippets** is off by default. Snippets may contain sensitive values and are limited to 1,024 characters per session. Monitoring data stays out of History. Closing the panel stops its refreshes.

<a id="locks"></a>

### Trace a lock wait to its source

Select **Lock waits** and choose **Checkout**. Follow the PIDs in **Lock chain** from waiter to blocker. **Stock sync** is waiting on **Warehouse** while holding a lock that **Checkout** needs. **Warehouse** is idle in a transaction and still holds its lock.

![Follow Checkout → Stock sync → Warehouse and inspect the idle transaction at the end of the chain](docs/images/lock-chain.gif)

[View the chain](docs/images/lock-chain.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=locks#demos)

Use **Blockers** to see which sessions other queries are waiting on. Permissions, sampling limits and changes between snapshots can hide dependencies. The panel cannot cancel or terminate another session.

<a id="risk"></a>

### Review transaction risk before committing

A stock update affects just one row, yet **Inventory sync** is waiting for it. Choose **View blocked sessions** to inspect the wait, then **Back to review**. After a minute, the commit dialog shows both the lock wait and the long transaction. The demo chooses **Back to results → Roll back**. Reopening Activity shows zero lock waits.

![Inspect the session waiting for the stock update, review both warnings and roll back to release the lock](docs/images/transaction-risk.gif)

[View the warning](docs/images/transaction-risk.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=risk#demos)

During SQL editor or Draft Diff review, a separate connection checks for direct waiters about every five seconds while the review is visible. Opening Activity keeps the rollback timer running. Limited visibility can leave the count unknown.

<a id="comparison"></a>

### Compare estimated and actual rows

With SQL guard on, expand **Estimated / Actual / Difference** in Results after a successful write. In this batch the second update moves 120 orders into `archived`. The third update now matches those orders. PostgreSQL estimated **1** row before the batch ran and reports **120** at execution. The **+119** warning is visible before rollback.

![Expand three updates to see 122 estimated and 241 actual row operations, with a difference of +119 on statement 3](docs/images/impact-comparison.gif)

[View the breakdown](docs/images/impact-comparison.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=comparison#demos)

Each write retains its statement number. Two updates to the same row count twice. The count comes from PostgreSQL even when the result grid is truncated. It describes execution and may include changes that are later rolled back. Draft Diff compares distinct previewed rows with rows updated.

PG Guard highlights at least 100 extra rows, or at least 10 extra rows with an increase of 50% or more. These cues apply to individual writes and comparable batch totals. They leave connection thresholds intact. Missing estimates and incomplete counts are labeled separately.

## Production behavior

| Environment | SQL guard | Read-only | History on open |
| --- | --- | --- | --- |
| Local | On by default | Optional | On |
| Staging | On by default | Optional | On |
| Prod | Required | On, with temporary write access | Off |

The three v0.4.0 demos below use a local PostgreSQL sample database with its connection labeled **Prod**.

<a id="prod-unlock"></a>

### Temporary Prod writes in v0.4.0

All saved Prod profiles open read-only, including profiles that previously allowed writes. In the workbench, choose **Read-only · Unlock** and verify the target. Select **One batch** (valid for five minutes) or **5, 15 or 30 minutes** of access. Choose **Lock now** to end access early. Switching connections or closing the app also ends access. The Rust backend keeps the grant in memory.

![Grant five minutes of write access, see the countdown and choose Lock now to restore read-only mode](docs/images/prod-unlock.gif)

[View the temporary write controls](docs/images/prod-unlock.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=unlock#demos)

<a id="row-thresholds"></a>

### Row thresholds in v0.4.0

With SQL guard enabled, PG Guard estimates `UPDATE`, `DELETE` and `MERGE` even with a `WHERE` clause. It checks individual statements and the sum of available estimates for the batch. Two statements affecting the same row count twice. Configure **SQL guard · Row thresholds** per connection.

| Default threshold | Action when exceeded |
| --- | --- |
| 10 rows | Show a notice without interrupting execution |
| 100 rows | Require confirmation before execution |
| 1,000 rows | Require transaction review before commit |

The highest applicable level wins. Set integer limits in ascending order from 0 to 1,000,000,000. Equal limits are allowed. On Prod, an unavailable estimate for these writes requires confirmation.

The demo filters orders by `status = 'cancelled'`. PostgreSQL estimates **120 rows**, above the **100-row** confirmation threshold. Choosing **Cancel** leaves all 120 orders unchanged.

![SQL guard pauses a filtered UPDATE before it runs because its estimated impact exceeds 100 rows](docs/images/row-thresholds.gif)

[View the threshold warning](docs/images/row-thresholds.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=thresholds#demos)

Draft Diff counts distinct primary keys in the preview and requires transaction review above the highest limit on guarded connections. In a managed transaction, if the reported write count exceeds that limit, acknowledge the actual count before committing.

<a id="prod-review"></a>

### Mandatory transaction review on Prod in v0.4.0

Even a one-row write requires review. In the demo, `RETURNING` shows stock dropping from **86 to 85** while the transaction is still **Uncommitted**. Choose **Roll back** to discard the change or **Commit… → Confirm commit** to save it.

![Review the pending stock change on Prod, confirm the commit and verify the saved stock of 85](docs/images/prod-review.gif)

[View the commit review](docs/images/prod-review.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=review#demos)

After unlocking, only a single recognized read can skip review. Prod writes, including **Draft Diff**, run in a transaction. You have **120 seconds** or the time left on the grant, whichever is shorter. Expiry cancels a running write or rolls back a pending transaction. Unsupported batches cannot fall back to automatic commit.

### Other safeguards

- Read-only mode accepts one supported read statement, verifies it with PostgreSQL and runs it inside a [read-only transaction](https://www.postgresql.org/docs/current/sql-set-transaction.html).
- The parser checks each statement, including nested writes. Unfiltered UPDATE and DELETE, obvious unconditional predicates, DROP, TRUNCATE, ALTER TABLE and unrecognized SQL prompt for review when guarded. A single-use confirmation expires in five minutes and is bound to the exact profile and operation. Read-only cannot be overridden by confirmation.
- **Filtered writes on Local and Staging can still commit without a prompt.** Dynamic SQL, extensions, functions, triggers and arbitrary predicates can have effects the parser cannot predict. Use least-privilege database roles and maintain backups.
- Results from arbitrary SQL, views, and tables without a supported primary key are read-only grids. Ordinary tables without inheritance children support single or composite keys. Generated, identity, key and non-writable columns are protected. The server rechecks the key, writable columns and old values of modified cells. It binds parameters and requires exactly one row per UPDATE. A conflict rolls back the batch. Verify database state before retrying an interrupted commit or unconfirmed cancellation.

### Impact estimates and rollback

#### Estimate the impact before running SQL

In this Local demo, an `UPDATE` without a `WHERE` clause would set every product's stock to zero. The guard estimates **6 rows**. Choosing **Cancel** leaves all six stock levels unchanged.

![PG Guard flags an unfiltered UPDATE, estimates six rows and cancels the update before it runs](docs/images/impact-estimate.gif)

[View the guard dialog as a still image](docs/images/impact-estimate.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=impact#demos)

**Estimated impact** shows candidate rows for flagged statements on a writable connection. PG Guard uses read-only `EXPLAIN` without `ANALYZE` for `UPDATE`, `DELETE` and `MERGE`, including the write inside [plain EXPLAIN](#sql-guard). For `TRUNCATE` and `DROP TABLE`, it uses catalog statistics only for a single ordinary table without children or `CASCADE`. Offline **Check SQL** only parses the batch.

Estimates can miss changes from earlier statements, triggers or cascades. Stale statistics can skew the count. PG Guard checks up to 16 eligible statements within three seconds. **Estimate unavailable** means the count is unknown, for example due to missing statistics, insufficient privileges, unsupported SQL or a timeout. The guard still requires confirmation even for an estimate of zero.

#### Roll back a stock change

Choose **Run in transaction** in the editor or the guard dialog on a writable connection. In the recording, `RETURNING` shows **85** units while the transaction is open. After **Roll back**, reopening the table shows the original **86**.

![Product 1 starts with 86 units. The uncommitted update returns 85. After rollback, Explorer shows 86 again.](docs/images/transaction-rollback.gif)

[View the uncommitted result as a still image](docs/images/transaction-rollback.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=rollback#demos)

This option supports queries, common writes and selected DDL. PG Guard rejects unsupported batches and explicit transaction commands such as `BEGIN` and `COMMIT` in this mode.

After execution, check **Results** while the batch is **Uncommitted**. Locks can remain held. Choose **Roll back** or **Commit… → Confirm commit** before the countdown ends. PG Guard rolls back the batch on execution error, cancellation or timeout. Rollback cannot undo a completed commit, sequence advances or external side effects.

**Try a rollback** in the [disposable Local database](#try-it-locally). Check **Run in transaction** before running this filtered update.

```sql
UPDATE public.products SET stock = stock - 1
WHERE product_id = 1 AND stock = 86
RETURNING product_id, product_name, stock;
```

The result shows `85`. Choose **Roll back** and reopen `public.products` in **Explorer** to verify that stock is still `86`.

**Test Prod locally in v0.4.0.** Add a second profile for the same disposable database and label it **Prod**. Set all three thresholds to `0`. The update above is blocked while locked. Unlock **One batch**, confirm the warning and review the uncommitted row. Choose **Roll back** and verify both the original stock and the return to read-only mode.

## Data on this device

SQLite stores connection metadata and the latest 100 history entries per profile in the local app data directory for `dev.pgguard.desktop` (Windows `%LOCALAPPDATA%\dev.pgguard.desktop\pg-guard.sqlite3`).

**History** uses one session switch for **SQL editor** and **Draft Diff**. Each eligible draft transaction saves at most one entry with the reviewed SQL, duration and outcome. Previews, discarded drafts, cancelled queries, rejected confirmations, manual rollbacks and review timeouts do not add entries. Earlier history keeps its **SQL editor** label. Selecting an entry loads it into the editor without running it. Running it there follows the manual SQL rules.

SQL history is **plain text** and may include old and new cell values. Statements over 64 KiB and SQL containing common secret markers are skipped. These checks cannot detect every sensitive value. Turn off recording for the session or clear saved entries under **History**. Changing a connection's target or environment or deleting it clears its history. Unsaved drafts stay in memory and are discarded on close.

Connection passwords go to Windows Credential Manager with [local-machine persistence](https://learn.microsoft.com/en-us/windows/win32/api/wincred/ns-wincred-credentialw), macOS Keychain or Linux Secret Service. There is no plaintext fallback. Changing host, port, database, user or TLS requires clearing or replacing a saved password. PG Guard does not export credentials to the renderer. OS-level backups and sync settings are managed by the operating system.

## SQL editor

**Ctrl/Cmd + Enter** follows the toolbar. With no selection, **Run SQL** submits the whole editor. With a selection, **Run selection** submits only the highlighted text, even if it is part of a statement. A whitespace-only selection does nothing. Guard checks, confirmation, statement numbers and history all refer to the submitted SQL. Check the selection carefully, especially the WHERE clause.

The editor highlights PostgreSQL keywords, common functions and types. Suggestions appear as you type, or press **Ctrl + Space**. Use **↑/↓** to choose, **Tab** or a click to accept, and **Esc** to dismiss. **Enter** accepts a suggestion only after you explicitly open the list or navigate it.

### Column completion

Give `public.products` the alias `p` and type `p.` to see its columns, PostgreSQL types and primary key markers. Narrow the list to `p.un` and press **Tab** to insert `p."unit_price"`. In the outer query below, `c.` offers only the two names the `catalog` CTE exposes, `item` and `price`.

![Typing p. shows four product columns, Tab completes unit_price, and c. suggests the two output aliases of the catalog CTE](docs/images/column-completion.gif)

[View the suggestions as a still image](docs/images/column-completion.jpg) · [Watch on the website](https://liuguowei4.github.io/pg-guard/?demo=completion#demos)

<details>
<summary>Try the SQL from the recording</summary>

Paste this into the editor with the [sample products table](#try-it-locally) available. Replace `p."unit_price"` in the filter with `p.`, or replace `c."price"` in the last line with `c.`. No need to run the query.

```sql
WITH catalog AS (
  SELECT p.product_name AS item, p.unit_price AS price
  FROM public.products AS p
  WHERE p."unit_price" >= 30
)
SELECT c."item", c."price" FROM catalog AS c;
```

</details>

The editor also looks after the cursor for `FROM` and `JOIN`, so aliases work in the select list. In a single-table query, press **Ctrl + Space** to suggest columns without a qualifier.

CTEs and derived tables expose their output columns. In this example, replace the outer `*` with `d.` to see `id`, `amount` and `double_amount`. The original `order_id` and other fields from `orders` stay out of the list.

```sql
WITH recent AS (
  SELECT order_id AS id, amount FROM public.orders
)
SELECT *
FROM (SELECT r.*, r.amount * 2 AS double_amount FROM recent r) AS d;
```

The editor recognizes explicit column lists, quoted aliases, `*` and `alias.*`. Direct references retain known column types. Give complex expressions an `AS` alias for reliable completion. The editor skips ambiguous output names and expressions whose names it cannot infer.

The editor shares Explorer's in-memory cache. The first lookup for a table or view reads its catalog metadata from the current PostgreSQL connection. It never sends the editor text for completion, runs the query or adds a history entry. Use **Refresh structure** or refresh Explorer after schema changes. Qualify the source table with its schema if the name is ambiguous.

### Running multiple statements

PG Guard sends the full batch to PostgreSQL for execution in one request. **Results** lists completed statements in order with their affected or returned row counts. The last result opens first. Select a statement with a click or the up and down arrow keys to inspect its grid or execution plan. CSV and JSON copy only the selected result's loaded rows, preserving NULL and excluding drafts.

With History enabled, each eligible batch adds at most one **SQL editor** entry. **Run in transaction** records success only after commit. Execution errors and commits rejected by PostgreSQL count as failures. A manual rollback, a review timeout or an unconfirmed commit adds no entry. If the client loses the commit response, check the database before retrying.

When PostgreSQL reports a statement error, **Results** selects the **Failed** entry and shows the original SQL and server error. Earlier results remain available. Their counts reflect work before the error, and changes may have rolled back.

Statements that never ran appear as **Skipped** in their original order. Select one to see its SQL and which statement stopped the batch. A syntax error can prevent even earlier statements from running. If PG Guard cannot reliably locate the failure, it displays a batch error and keeps only confirmed results.

By default, each run opens a fresh session. Finish explicit transactions in the same batch. **Run in transaction** keeps its session open for the commit or rollback decision only. Temporary tables and session settings do not carry over to the next run.

Each result displays up to 5,000 rows. All results in one batch share a display budget of about 8 MiB. Larger queries may still run to completion. Use LIMIT to bound server work.

## Development

Install Node.js 22.12+, current stable Rust (1.89+ for file locking) and the [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/). On Windows, use the MSVC toolchain with Desktop development with C++, the Windows SDK and WebView2. Linux also needs Secret Service, D-Bus and OpenSSL development libraries. Target PostgreSQL 12+ for table editing. Windows x64 is the primary validation platform.

```sh
npm ci
npm run tauri dev
```

Use `npm run tauri build -- --no-bundle` to build a standalone executable or `npm run tauri build` for native installers. `npm run dev` alone serves a UI preview with no database access.

### Checks

[Check demos and downloads](https://github.com/liuguowei4/pg-guard/actions/workflows/links.yml) runs on every push and when a release or pre-release is published. A push checks the most recently published version, including pre-releases. A publication checks the event's tag. Use **Run workflow** on `main` to recheck after editing release notes or replacing an asset.

Each README, both versions of the website and new release notes must include all 13 GIFs exactly once. The v0.5.0 notes may keep the original nine. The v0.3.0 and v0.4.0 notes may keep a complete set of six or nine. The workflow decodes every frame and opens all 26 website demo tabs in Chrome.

Keep the Windows x64 ZIP and SHA256 links on all five pages in sync with the published version. The workflow downloads both files, verifies the checksum and reads every ZIP entry without running the app.

Run the checker tests offline with Python 3.12 after installing the check dependencies in a virtual environment.

```sh
python -m pip install -r scripts/link_check/requirements.txt
python -m unittest discover -s scripts/link_check -v
```

Run the application checks separately.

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

The script starts a disposable cluster on a random loopback port, runs the tests and removes the cluster. The tests use temporary OS credentials and an in-memory history database. They cover batch failures at each position, retained and skipped results, permission errors, Prod write access, row thresholds, transaction review, Draft Diff commit and rollback, and one history entry per recorded batch.

For an existing **disposable** cluster on 127.0.0.1, set `PG_GUARD_TEST_PORT` and optionally `PG_GUARD_TEST_PASSWORD` for the postgres database and role, then run `cargo test --workspace --locked -- --ignored`. Set `PG_GUARD_TEST_DATABASE` to override the database for the desktop IPC test only. Never use production credentials or a shared database for the tests.

### Layout

- `src-tauri/` starts the window, opens SQLite, registers IPC and owns cancellation state.
- `crates/pg-core/src/` separates profiles and history (`storage`), OS credentials (`vault`), PostgreSQL sessions and catalog access (`postgres`), AST analysis (`guard`), confirmations (`policy`), impact estimates (`impact`), row thresholds (`thresholds`), transaction review (`transaction`) and grid edits (`diff`).
- `src/api/` contains the typed IPC client. `src/features/` separates connections, explorer, SQL editor and virtualized results. Future SSH connections belong at the session boundary, JSONB editors in the grid, and lock diagnostics in dedicated catalog queries.

Distributed under the [MIT license](LICENSE).
