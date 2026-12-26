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

function TestWorkbench() {
  const [sql, setSql] = useState(buffer);
  const [busy, setBusy] = useState(false);
  return <Workbench profile={profile} objects={objects} object={null} clearObject={() => {}}
    sql={sql} setSql={setSql} busy={busy} setBusy={setBusy} dirty={false} setDirty={() => {}} edit={() => {}}/>;
}

let host: HTMLElement;
let input: HTMLTextAreaElement;
beforeAll(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  HTMLDialogElement.prototype.showModal = function() { this.open = true; };
  HTMLDialogElement.prototype.close = function() { this.open = false; };
});
afterAll(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
});
beforeEach(async () => {
  vi.spyOn(api, "run").mockResolvedValue({ status: "complete", results: [] });
  vi.spyOn(api, "history").mockResolvedValue([
    { id: 1, source: "editor", sql: buffer, timestamp: "", success: true, durationMs: 3 },
  ]);
  host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => root.render(<TestWorkbench/>));
  input = host.querySelector("textarea")!;
  return async () => {
    await act(async () => root.unmount());
    host.remove();
  };
});
afterEach(() => { vi.restoreAllMocks(); });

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
    status: "warning", token: "once",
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
