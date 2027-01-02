// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { DbObject, Profile } from "../../api/types";
import { Workbench } from "./Workbench";

const profile: Profile = {
  id: "test", name: "Test", environment: "Local", database: "postgres", host: "localhost", port: 5432,
  user: "local", guard: true, readOnly: false, group: "", tls: false, hasPassword: false,
};
const objects: DbObject[] = ["orders", "products"].map(name => ({ kind: "table", name, schema: "public", parent: null }));
const risky = "EXPLAIN UPDATE public.orders SET status = 'paid';";
const buffer = "SELECT '开头';\n" + risky + "\nSELECT 2;";

const setTransactionOpen = vi.fn();

function TestWorkbench({readOnly = false, prod = false, table = false}: {
  readOnly?: boolean; prod?: boolean; table?: boolean;
}) {
  const [sql, setSql] = useState(buffer);
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(false);
  return <Workbench profile={{...profile,readOnly,environment:prod ? "Prod" : "Local"}}
    objects={objects} object={table ? objects[0] : null} clearObject={() => {}}
    sql={sql} setSql={setSql} busy={busy} setBusy={setBusy} dirty={dirty} setDirty={setDirty}
    setTransactionOpen={setTransactionOpen} edit={() => {}}/>;
}

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
let input: HTMLTextAreaElement;
beforeAll(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  HTMLElement.prototype.scrollIntoView = vi.fn();
  HTMLDialogElement.prototype.showModal = function() { this.open = true; };
  HTMLDialogElement.prototype.close = function() { this.open = false; };
});
afterAll(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
});
beforeEach(async () => {
  setTransactionOpen.mockClear();
  vi.spyOn(api, "run").mockResolvedValue({ status: "complete", results: [] });
  vi.spyOn(api, "transactionRisk").mockResolvedValue({ pid: 71, blockedPids: [], limited: false, transactionMs: 3400 });
  vi.spyOn(api, "history").mockResolvedValue([
    { id: 1, source: "editor", sql: buffer, timestamp: "", success: true, durationMs: 3 },
  ]);
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => root.render(<TestWorkbench/>));
  input = host.querySelector("textarea")!;
  return async () => {
    await act(async () => root.unmount());
    host.remove();
  };
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

const runButton = () => host.querySelector<HTMLButtonElement>(".toolbar .primary")!;
async function select(sql: string) {
  await act(async () => {
    input.focus();
    const start = input.value.indexOf(sql);
    input.setSelectionRange(start, start + sql.length);
    document.dispatchEvent(new Event("selectionchange"));
  });
}
async function key(key: string, modifiers: KeyboardEventInit = {}) {
  await act(async () => { input.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...modifiers })); });
}
async function type(value: string) {
  await act(async () => {
    input.focus();
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

it("reviews only the selected SQL and confirms that exact text after focus moves", async () => {
  vi.mocked(api.run).mockResolvedValueOnce({
    status: "warning", token: "once", estimates: [], canTransact: false,
    warnings: [{ code: "UPDATE_WITHOUT_WHERE", statement: 1, message: "Missing WHERE" }],
  });
  await select(risky);
  expect(runButton().textContent).toBe("Run selection");
  await act(async () => { runButton().focus(); runButton().click(); });
  expect(api.run).toHaveBeenCalledExactlyOnceWith("test", risky, true, undefined);
  expect(host.querySelector("dialog pre")?.textContent).toBe(risky);
  expect(input.readOnly).toBe(true);
  input.setSelectionRange(0, 0);
  await act(async () => host.querySelector<HTMLButtonElement>("dialog .danger")!.click());
  expect(api.run).toHaveBeenNthCalledWith(2, "test", risky, true, "once");
  expect(input.value).toBe(buffer);
});

it("honors the history switch and never falls back to the full batch for whitespace", async () => {
  await act(async () => host.querySelectorAll<HTMLButtonElement>(".result-tabs button")[1].click());
  await act(async () => host.querySelector<HTMLInputElement>(".history input")!.click());
  await select("\n");
  expect(runButton().disabled).toBe(true);
  await key("Enter", { ctrlKey: true });
  expect(api.run).not.toHaveBeenCalled();
  await select("SELECT 2;");
  await key("Enter", { metaKey: true });
  expect(api.run).toHaveBeenCalledExactlyOnceWith("test", "SELECT 2;", false, undefined);
});

it("clears a stale selection even when loading the same SQL from history", async () => {
  await select("SELECT 2;");
  await act(async () => host.querySelectorAll<HTMLButtonElement>(".result-tabs button")[1].click());
  await act(async () => host.querySelector<HTMLButtonElement>(".history > button")!.click());
  expect(runButton().textContent).toBe("Run SQL");
  expect(api.run).not.toHaveBeenCalled();
  await act(async () => runButton().click());
  expect(api.run).toHaveBeenCalledExactlyOnceWith("test", buffer, true, undefined);
});

it("accepts completions by keyboard or mouse without running SQL, including a quoted schema", async () => {
  await type("sel");
  await key("Tab");
  expect(input.value).toBe("SELECT");
  await type("SELECT * FROM pub");
  await key(" ", { ctrlKey: true });
  await key("Enter");
  expect(input.value).toBe('SELECT * FROM "public".');
  await key("ArrowDown");
  await key("Tab");
  expect(input.value).toBe('SELECT * FROM "public"."products"');
  await type("SELECT * FROM public.");
  await key("Escape");
  expect(host.querySelector('[role="listbox"]')).toBeNull();
  await key(" ", { ctrlKey: true });
  await act(async () => host.querySelector<HTMLElement>('[role="option"]')!.click());
  expect(input.value).toBe('SELECT * FROM public."orders"');
  expect(api.run).not.toHaveBeenCalled();
});

it("does not use an ordinary newline to change a keyword or silently qualify a table", async () => {
  for (const sql of ["WHERE id IN", "UPDATE orders"]) {
    await type(sql);
    await key("Enter");
    expect(input.value).toBe(sql);
  }
  expect(api.run).not.toHaveBeenCalled();
});

it("will not run the full buffer if a Run selection click loses its range", async () => {
  await select("SELECT 2;");
  await act(async () => {
    input.setSelectionRange(0, 0);
    runButton().click();
  });
  expect(api.run).not.toHaveBeenCalled();
});

it("leaves IME input alone and never executes a repeated shortcut", async () => {
  await type("sel");
  await key("Enter", { ctrlKey: true, isComposing: true });
  await key("Enter", { isComposing: true });
  expect(input.value).toBe("sel");
  await key("Enter", { ctrlKey: true, repeat: true });
  expect(api.run).not.toHaveBeenCalled();
});

const update = "UPDATE orders SET status = 'paid';";
const warning = {
  status: "warning" as const, token: "review", canTransact: true,
  warnings: [{ code: "UPDATE_WITHOUT_WHERE", statement: 1, message: "Missing WHERE" }],
  estimates: [{ statement: 1, rows: 25, reason: "Planner estimate" }],
};
const affected = { command: "UPDATE", columns: [], rows: [], affected: 23, truncated: false, editable: null };
const held = {
  status: "complete" as const, results: [affected], transaction: { token: "open", remainingMs: 120_000 },
};
const click = async (selector: string) => act(async () => host.querySelector<HTMLElement>(selector)!.click());
const mode = ".transaction-mode input";

it("inspects waits during a query without losing the editor, starting another query or cancelling it", async () => {
  let finish!: (response: typeof held) => void;
  vi.mocked(api.run).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const activity = vi.spyOn(api, "activity").mockResolvedValue({ sessions: [], limited: false, truncated: false });
  const cancel = vi.spyOn(api, "cancel");
  expect(activity).not.toHaveBeenCalled();
  await click(".toolbar .primary");
  await click(".open-activity");
  expect(activity).toHaveBeenCalledExactlyOnceWith("test", false);
  expect(host.querySelector(".activity-dialog")).not.toBeNull();
  await act(async () => finish(held));
  expect(host.querySelector(".activity-dialog")).toBeNull();
  expect(host.querySelector(".transaction-bar")).not.toBeNull();
  expect(input.value).toBe(buffer);
  expect(api.run).toHaveBeenCalledTimes(1);
  expect(cancel).not.toHaveBeenCalled();
});

it("shows a live lock warning, links to the holding PID, compares the actual count and stops polling on rollback", async () => {
  vi.useFakeTimers();
  vi.spyOn(api, "transactionStatus").mockResolvedValue(100_000);
  const finish = vi.spyOn(api, "finishTransaction").mockResolvedValue("rolledBack");
  vi.mocked(api.transactionRisk).mockResolvedValue({pid: 71, blockedPids: [81], limited: false, transactionMs: 63_000});
  vi.mocked(api.run).mockResolvedValueOnce({...held, impact: [
    {statement: 1, command: "UPDATE", estimated: 3, actual: 23, partial: false, reason: null},
  ]});
  const row = {user: "sample", application: "PG Guard", state: "active", queryMs: 4000, transactionMs: 10_000,
    waitType: null, waitEvent: null, sql: null};
  vi.spyOn(api, "activity").mockResolvedValue({sessions: [
    {...row, pid: 81, waitType: "Lock", waitEvent: "transactionid", blockers: [71]},
    {...row, pid: 71, state: "idle in transaction", blockers: []},
  ], limited: false, truncated: false});
  await click(mode);
  await click(".toolbar .primary");
  expect(api.transactionRisk).toHaveBeenCalledExactlyOnceWith("test", "open");
  expect(host.querySelector(".tx-risk")?.textContent).toContain("Blocking 1 session");
  expect(host.querySelector(".tx-risk")?.textContent).toContain("Long transaction 63s");
  expect(host.querySelector(".impact-summary")?.textContent).toContain("Difference +20");
  await click(".tx-risk button");
  expect(host.querySelector(".activity-detail")?.textContent).toContain("PID 71");
  expect(host.querySelector(".activity-detail")?.textContent).toContain("81");
  await click('[aria-label="Close activity"]');
  await click(".transaction-bar .commit");
  expect(host.querySelector("dialog .tx-risk")?.textContent).toContain("Blocking 1 session");
  expect(host.querySelector("dialog")?.textContent).toContain("significantly exceeds");
  vi.mocked(api.transactionRisk).mockResolvedValue({pid: 71, blockedPids: [], limited: true, transactionMs: null});
  await act(async () => vi.advanceTimersByTimeAsync(5000));
  expect(host.querySelector("dialog .tx-risk")?.textContent).toContain("Lock status unknown");
  expect(host.querySelector("dialog .tx-risk")?.textContent).not.toContain("No direct");
  await click("dialog footer button");
  await click(".transaction-bar .primary");
  expect(finish).toHaveBeenCalledExactlyOnceWith("test", "open", false);
  await act(async () => vi.advanceTimersByTimeAsync(15_000));
  expect(api.transactionRisk).toHaveBeenCalledTimes(2);
  expect(api.run).toHaveBeenCalledTimes(1);
});

it("keeps rollback available when observation fails and does not apply late observations to the next batch", async () => {
  vi.useFakeTimers();
  let resolveRisk!: (sample: Awaited<ReturnType<typeof api.transactionRisk>>) => void;
  vi.mocked(api.transactionRisk).mockReturnValueOnce(new Promise(resolve => { resolveRisk = resolve; }))
    .mockRejectedValueOnce(new Error("monitor offline"));
  vi.mocked(api.run).mockResolvedValueOnce(held).mockResolvedValueOnce({...held, transaction: {...held.transaction, token: "other"}});
  const finish = vi.spyOn(api, "finishTransaction").mockResolvedValue("rolledBack");
  await click(".toolbar .primary");
  await click(".transaction-bar .primary");
  await click(".toolbar .primary");
  await act(async () => resolveRisk({pid: 16, blockedPids: [1], limited: false, transactionMs: null}));
  expect(host.querySelector(".tx-risk")?.textContent).toContain("Lock status unavailable");
  expect(host.querySelector(".tx-risk")?.textContent).not.toContain("PID 16");
  await click(".transaction-bar .primary");
  expect(finish).toHaveBeenLastCalledWith("test", "other", false);
});

async function openProd(table = false) {
  vi.spyOn(api, "unlockWrites").mockImplementation(async (_, minutes) => ({
    token: "temporary", remainingMs: (minutes || 5) * 60000, once: minutes === 0,
  }));
  vi.spyOn(api, "writeStatus").mockResolvedValue(295_000);
  vi.spyOn(api, "lockWrites").mockResolvedValue(undefined);
  await act(async () => root.render(<TestWorkbench key="prod" prod readOnly table={table}/>));
  input = host.querySelector("textarea")!;
}

async function unlock() {
  await click(".target-bar .readonly");
  await click("dialog .danger");
}

it("keeps advisory row notices separate from the statements requiring confirmation", async () => {
  vi.mocked(api.run).mockResolvedValueOnce({ ...warning, notices: [
    { statement: 2, code: "ROW_NOTICE", message: "Statement 2 may affect 15 rows." },
  ] });
  await type(update + " DELETE FROM orders WHERE quantity > 5;");
  await click(".toolbar .primary");
  expect(host.querySelectorAll("dialog .impact-list li")).toHaveLength(1);
  expect(host.querySelector("dialog .impact-notices")?.textContent).toContain("15 rows");
});

it("requires an explicit Prod unlock and acknowledges the actual count, never the estimate", async () => {
  const finish = vi.spyOn(api, "finishTransaction").mockResolvedValue("committed");
  await openProd();
  expect(host.querySelector(mode)).toBeNull();
  expect(host.textContent).toContain("History off");
  await click(".target-bar .readonly");
  await click("dialog footer button");
  expect(api.unlockWrites).not.toHaveBeenCalled();
  await unlock();
  expect(api.unlockWrites).toHaveBeenCalledExactlyOnceWith("test", 0);
  expect(host.querySelector(".temporary-writes")?.textContent).toContain("One batch");
  vi.mocked(api.run).mockResolvedValueOnce({ ...warning, requiredTransaction: true })
    .mockResolvedValueOnce({ ...held, transaction: { ...held.transaction, affected: 1205, overLimit: true } });
  await type(update);
  await click(".toolbar .primary");
  expect(api.run).toHaveBeenCalledWith("test", update, false, undefined, false, "temporary");
  expect(host.querySelector("dialog .danger")).toBeNull();
  await click("dialog .primary");
  expect(api.run).toHaveBeenLastCalledWith("test", update, false, "review", true, "temporary");
  expect(host.querySelector(".over-limit")?.textContent).toContain((1205).toLocaleString());
  await click(".transaction-bar .commit");
  expect(host.querySelector<HTMLButtonElement>("dialog .danger")!.disabled).toBe(true);
  await click(".limit-ack input");
  await click("dialog footer button");
  await click(".transaction-bar .commit");
  await click("dialog .danger");
  expect(finish).not.toHaveBeenCalled();
  await click(".limit-ack input");
  await click("dialog .danger");
  expect(finish).toHaveBeenCalledExactlyOnceWith("test", "open", true, 1205);
  expect(host.querySelector(".target-bar .readonly")).not.toBeNull();
});

it("keeps a timed grant after rollback, supports manual lock and revokes when switching connections", async () => {
  await openProd();
  await click(".target-bar .readonly");
  await click(".access-options label:nth-of-type(3) input");
  await click("dialog .danger");
  expect(api.unlockWrites).toHaveBeenCalledWith("test", 15);
  expect(host.querySelector(".temporary-writes")?.textContent).toContain("15:00");
  vi.mocked(api.run).mockResolvedValueOnce(held);
  vi.spyOn(api, "finishTransaction").mockResolvedValue("rolledBack");
  await click(".toolbar .primary");
  await click(".transaction-bar .primary");
  await click(".temporary-writes");
  expect(api.lockWrites).toHaveBeenCalledExactlyOnceWith("test", "temporary");
  await unlock();
  await act(async () => root.render(<TestWorkbench key="other"/>));
  expect(api.lockWrites).toHaveBeenCalledTimes(2);
  expect(host.querySelector(".temporary-writes")).toBeNull();
});

it("closes a stale SQL review when the backend expires the grant", async () => {
  vi.useFakeTimers();
  await openProd();
  await unlock();
  vi.mocked(api.run).mockResolvedValueOnce(warning);
  await click(".toolbar .primary");
  expect(host.querySelector(".sql-review")).not.toBeNull();
  vi.mocked(api.writeStatus).mockResolvedValue(0);
  await act(async () => vi.advanceTimersByTimeAsync(5000));
  expect(host.querySelector(".sql-review")).toBeNull();
  expect(host.querySelector(".target-bar .readonly")).not.toBeNull();
  expect(api.run).toHaveBeenCalledTimes(1);
});

it("invalidates a stale Draft Diff preview, then holds the next draft until explicit commit and refresh", async () => {
  const table = { schema: "public", name: "orders" };
  const data = {
    columns: ["id", "status"], rows: [["1", "pending"]], affected: 1, truncated: false,
    editable: { table, primaryKey: ["id"], writable: ["status"] },
  };
  const browse = vi.spyOn(api, "browse").mockResolvedValueOnce(data).mockResolvedValue({ ...data, rows: [["1", "paid"]] });
  const plan = { token: "stale", sql: update, rows: 1, requiredTransaction: true };
  const preview = vi.spyOn(api, "preview").mockResolvedValueOnce(plan).mockResolvedValue({ ...plan, token: "fresh" });
  const apply = vi.spyOn(api, "apply").mockResolvedValue({ affected: 1, transaction: held.transaction });
  const finish = vi.spyOn(api, "finishTransaction").mockResolvedValue("committed");
  await openProd(true);
  await unlock();
  await act(async () => {
    host.querySelector("tbody td:last-child")!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  });
  await act(async () => {
    const cell = host.querySelector(".pg-grid-dialog textarea")!;
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(cell, "paid");
    cell.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await click(".pg-grid-actions .pg-grid-primary");
  await click(".pg-grid-tools .pg-grid-primary");
  expect(preview).toHaveBeenCalledWith("test", table, ["id"], expect.any(Array), "temporary");
  expect(host.querySelector(".pg-grid-dialog")?.textContent).toContain("Run in transaction");
  vi.mocked(api.writeStatus).mockResolvedValueOnce(0);
  await act(async () => { window.dispatchEvent(new Event("focus")); });
  expect(host.querySelector(".pg-grid-dialog")).toBeNull();
  expect(host.textContent).toContain("Unlock writes to review");
  expect(apply).not.toHaveBeenCalled();
  await unlock();
  await click(".pg-grid-tools .pg-grid-primary");
  await click(".pg-grid-actions .pg-grid-primary");
  expect(apply).toHaveBeenCalledExactlyOnceWith("test", "fresh", false, "temporary");
  expect(host.querySelector(".batch-impact")?.textContent).toContain("Draft Diff · 1 row affected");
  expect(host.querySelector(".impact-summary")?.textContent).toContain("Previewed 1");
  expect(host.querySelector(".impact-summary")?.textContent).toContain("Actual 1");
  expect(finish).not.toHaveBeenCalled();
  expect(browse).toHaveBeenCalledTimes(1);
  await click(".transaction-bar .commit");
  await click("dialog .danger");
  expect(finish).toHaveBeenCalledExactlyOnceWith("test", "open", true);
  expect(browse).toHaveBeenCalledTimes(2);
  expect(host.querySelector("tbody td:last-child")?.textContent).toBe("paid");
  expect(host.querySelector(".temporary-writes")).toBeNull();
});

it("shows a notice without prompting and prevents autocommit above the mandatory review threshold", async () => {
  vi.mocked(api.run).mockResolvedValueOnce({
    status: "complete", results: [affected],
    notices: [{ code: "ROW_NOTICE", statement: 1, message: "Above 10 rows" }],
  }).mockResolvedValueOnce({ ...warning, requiredTransaction: true });
  await click(".toolbar .primary");
  expect(host.querySelector(".impact-notices")?.textContent).toContain("Above 10 rows");
  expect(host.querySelector("dialog")).toBeNull();
  await click(".toolbar .primary");
  expect(host.querySelector("dialog .danger")).toBeNull();
  expect(host.querySelector("dialog .primary")?.textContent).toContain("Run in transaction");
  expect(host.querySelector(".impact-notices")).toBeNull();
});

it("distinguishes zero and unknown impact and never runs SQL on cancel", async () => {
  vi.mocked(api.run).mockResolvedValueOnce({
    ...warning,
    warnings: [...warning.warnings, { code: "DROP", statement: 2, message: "Drops a table" }],
    estimates: [{ statement: 2, rows: null, reason: "Unsupported command" }, { statement: 1, rows: 0, reason: null }],
  });
  await type(update + " DROP TABLE t;");
  await click(".toolbar .primary");
  const warnings = host.querySelectorAll(".impact-list li");
  expect(warnings[0].textContent).toContain("Estimated impact · 0 rows");
  expect(warnings[1].textContent).toContain("Estimate unavailable");
  expect(warnings[1].textContent).toContain("Unsupported command");
  await click("dialog footer button");
  expect(api.run).toHaveBeenCalledTimes(1);
  expect(setTransactionOpen).not.toHaveBeenCalled();
});

it("holds only reviewed SQL, pins results and blocks another run until rollback", async () => {
  const finish = vi.spyOn(api, "finishTransaction").mockResolvedValue("rolledBack");
  vi.mocked(api.run).mockResolvedValueOnce(warning).mockResolvedValueOnce(held);
  await type(update + " SELECT 2;");
  await select(update);
  await click(".toolbar .primary");
  expect(host.querySelector(".estimate")?.textContent).toContain("25 rows");
  expect(host.querySelector(".impact-list")?.textContent).toContain("Planner estimate");
  input.setSelectionRange(0, 0);
  await click("dialog .primary");
  expect(api.run).toHaveBeenNthCalledWith(2, "test", update, true, "review", true);
  expect(input.readOnly).toBe(true);
  expect(host.querySelector(".transaction-sql")?.textContent).toBe(update);
  expect(host.querySelector(".transaction-bar")?.textContent).toContain("2:00");
  expect(host.querySelector(".result-panel")?.textContent).toContain("23 rows affected");
  expect(host.querySelector<HTMLButtonElement>(".result-tabs button:nth-child(2)")?.disabled).toBe(true);
  expect(setTransactionOpen).toHaveBeenLastCalledWith(true);
  await key("Enter", {ctrlKey: true});
  expect(api.run).toHaveBeenCalledTimes(2);
  await click(".transaction-bar .primary");
  expect(finish).toHaveBeenCalledExactlyOnceWith("test", "open", false);
  expect(setTransactionOpen).toHaveBeenLastCalledWith(false);
  expect(input.value).toBe(update + " SELECT 2;");
  expect(input.readOnly).toBe(false);
  expect(host.querySelector(".notice")?.textContent).toContain("Transaction rolled back");
});

it("preserves managed mode across confirmation and requires an explicit commit after reviewing tabs", async () => {
  const finish = vi.spyOn(api, "finishTransaction").mockResolvedValue("committed");
  vi.mocked(api.run).mockResolvedValueOnce(warning).mockResolvedValueOnce({
    ...held, results: [affected, {...affected, affected: 3}],
  });
  await type(update + update);
  await click(mode);
  await key("Enter", {ctrlKey: true});
  expect(api.run).toHaveBeenCalledExactlyOnceWith("test", update + update, true, undefined, true);
  expect(host.querySelector("dialog .danger")).toBeNull();
  await click("dialog .primary");
  expect(api.run).toHaveBeenNthCalledWith(2, "test", update + update, true, "review", true);
  await click('[role="tab"]');
  expect(host.querySelector('[role="tabpanel"]')?.textContent).toContain("23 rows affected");
  await click(".transaction-bar .commit");
  expect(host.querySelector("dialog pre")?.textContent).toBe(update + update);
  await click("dialog footer button");
  expect(finish).not.toHaveBeenCalled();
  await click(".transaction-bar .commit");
  await click("dialog .danger");
  expect(finish).toHaveBeenCalledExactlyOnceWith("test", "open", true);
  expect(host.querySelector(".notice")?.textContent).toBe("Transaction committed");
});

it("disables the managed mode for read-only connections", async () => {
  await act(async () => root.render(<TestWorkbench readOnly/>));
  expect(host.querySelector<HTMLInputElement>(mode)?.disabled).toBe(true);
});

it("clears the lock and commit confirmation if the server ends the session early", async () => {
  vi.useFakeTimers();
  vi.mocked(api.run).mockResolvedValueOnce(held);
  const status = vi.spyOn(api, "transactionStatus").mockResolvedValue(0);
  const finish = vi.spyOn(api, "finishTransaction");
  await click(mode);
  await click(".toolbar .primary");
  await click(".transaction-bar .commit");
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(status).toHaveBeenCalledWith("test", "open");
  expect(finish).not.toHaveBeenCalled();
  expect(host.querySelector("dialog")).toBeNull();
  expect(setTransactionOpen).toHaveBeenLastCalledWith(false);
  expect(host.textContent).toContain("Transaction expired");
});

it("reports a deferred database rejection and preserves results without offering a retry", async () => {
  vi.mocked(api.run).mockResolvedValueOnce(held);
  vi.spyOn(api, "finishTransaction").mockResolvedValue({rejected: "23505: duplicate key"});
  await click(mode);
  await click(".toolbar .primary");
  await click(".transaction-bar .commit");
  await click("dialog .danger");
  expect(host.querySelector('[role="alert"]')?.textContent).toContain("Commit rejected. Transaction rolled back. 23505");
  expect(host.querySelector(".transaction-bar")).toBeNull();
  expect(host.querySelector(".result-panel")?.textContent).toContain("23 rows affected");
  expect(setTransactionOpen).toHaveBeenLastCalledWith(false);
});

it("does not claim rollback or commit when the commit response is lost", async () => {
  vi.mocked(api.run).mockResolvedValueOnce(held);
  vi.spyOn(api, "finishTransaction").mockRejectedValue("Disconnected");
  vi.spyOn(api, "transactionStatus").mockResolvedValue(0);
  await click(mode);
  await click(".toolbar .primary");
  await click(".transaction-bar .commit");
  await click("dialog .danger");
  expect(host.querySelector('[role="alert"]')?.textContent).toContain("Commit unconfirmed");
  expect(host.querySelector(".notice")).toBeNull();
  expect(host.textContent).not.toContain("rolled back");
  expect(host.querySelector(".result-panel")?.textContent).toContain("23 rows affected");
  expect(setTransactionOpen).toHaveBeenLastCalledWith(false);
});

it("does not let a stale status response unlock the editor during a commit", async () => {
  let sendStatus!: (remaining: number) => void;
  let sendCommit!: (value: "committed") => void;
  vi.mocked(api.run).mockResolvedValueOnce(held);
  vi.spyOn(api, "transactionStatus").mockReturnValue(new Promise(resolve => { sendStatus = resolve; }));
  const finish = vi.spyOn(api, "finishTransaction").mockReturnValue(new Promise(resolve => { sendCommit = resolve; }));
  await click(mode);
  await click(".toolbar .primary");
  await act(async () => { window.dispatchEvent(new Event("focus")); });
  await click(".transaction-bar .commit");
  const confirm = host.querySelector<HTMLButtonElement>("dialog .danger")!;
  await act(async () => { confirm.click(); confirm.click(); });
  await act(async () => sendStatus(0));
  expect(finish).toHaveBeenCalledExactlyOnceWith("test", "open", true);
  expect(setTransactionOpen).toHaveBeenLastCalledWith(true);
  expect(input.readOnly).toBe(true);
  expect(host.querySelector(".transaction-bar")?.textContent).toContain("Committing");
  await act(async () => sendCommit("committed"));
  expect(setTransactionOpen).toHaveBeenLastCalledWith(false);
  expect(host.textContent).toContain("Transaction committed");
});

it("keeps history off across review and allows only rollback after a rejected commit", async () => {
  vi.mocked(api.run).mockResolvedValueOnce(warning).mockResolvedValueOnce(held);
  vi.spyOn(api, "transactionStatus").mockResolvedValue(30_000);
  const finish = vi.spyOn(api, "finishTransaction").mockRejectedValueOnce("Commit rejected").mockResolvedValue("rolledBack");
  await click(".result-tabs button:nth-child(2)");
  await click(".history input");
  await select(risky);
  await click(mode);
  await click(".toolbar .primary");
  await click("dialog .primary");
  expect(api.run).toHaveBeenNthCalledWith(1, "test", risky, false, undefined, true);
  expect(api.run).toHaveBeenNthCalledWith(2, "test", risky, false, "review", true);
  await click(".transaction-bar .commit");
  await click("dialog .danger");
  expect(host.querySelector("dialog")).toBeNull();
  expect(host.querySelector(".transaction-bar")?.textContent).toContain("0:30");
  expect(host.querySelector<HTMLButtonElement>(".transaction-bar .commit")?.disabled).toBe(true);
  await click(".transaction-bar .primary");
  expect(finish.mock.calls).toEqual([["test", "open", true], ["test", "open", false]]);
  expect(host.textContent).toContain("History off");
  expect(input.value.slice(input.selectionStart, input.selectionEnd)).toBe(risky);
});

it("keeps the completed prefix and marks a failed managed batch as rolled back", async () => {
  vi.mocked(api.run).mockResolvedValueOnce({
    status: "failed", error: "22012: division by zero", results: [affected],
    failed: {statement: 2, command: "SELECT", sql: "SELECT 1/0;"}, skipped: [],
  });
  await type(update + " SELECT 1/0;");
  await click(mode);
  await click(".toolbar .primary");
  expect(host.querySelector('[role="alert"]')?.textContent).toContain("Transaction rolled back");
  expect(host.textContent).toContain("23 rows affected");
  expect(host.textContent).toContain("22012");
  expect(setTransactionOpen).not.toHaveBeenCalled();
});

it("keeps TRUNCATE counts unavailable in the transaction grid, statement tab and footer", async () => {
  const result = { ...affected, affected: 0 };
  vi.mocked(api.run).mockResolvedValueOnce({
    ...held, results: [result, { ...result, command: "TRUNCATE" }],
  });
  await type("UPDATE orders SET status = 'paid' WHERE false; TRUNCATE orders;");
  await click(mode);
  await click(".toolbar .primary");
  expect(host.querySelector(".transaction-bar")?.textContent).toContain("Uncommitted");
  expect(host.querySelector('[role="tab"][aria-selected="true"]')?.textContent).toContain("Row count unavailable");
  expect(host.querySelector(".pg-grid-empty")?.textContent).toBe("Statement completed · Row count unavailable");
  expect(host.querySelector(".work-status")?.textContent).toContain("Row count unavailable");
  await click('[role="tab"]');
  expect(host.querySelector(".pg-grid-empty")?.textContent).toBe("Statement completed · 0 rows affected");
  expect(host.querySelector(".work-status")?.textContent).toContain("0 rows affected");
});
