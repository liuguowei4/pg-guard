// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import App from "../../App";
import { api } from "../../api/client";
import type { RelationDetails } from "../../api/types";

const column = { notNull: true, identity: null, generated: false, defaultExpression: null, comment: null };
const orders: RelationDetails = {
  columns: [
    { ...column, name: "order_id", dataType: "integer" },
    { ...column, name: "amount", dataType: "numeric(12,2)" },
  ],
  primaryKey: ["order_id"], indexes: [], constraints: [], comment: null,
};
const products = { ...orders, columns: [{ ...column, name: "product_id", dataType: "integer" }], primaryKey: ["product_id"] };

let host: HTMLElement;
let input: HTMLTextAreaElement;
const options = () => Array.from(host.querySelectorAll('[role="option"]'), el => el.textContent);
const labels = () => Array.from(host.querySelectorAll('[role="option"] > span'), el => el.textContent);
const flush = () => act(async () => { await vi.runAllTimersAsync(); });

beforeAll(() => { vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true); });
afterAll(() => { vi.unstubAllGlobals(); });
beforeEach(async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  vi.spyOn(api, "list").mockResolvedValue([{
    id: "local", name: "Demo", environment: "Local", database: "demo", host: "localhost", port: 5432,
    user: "local", guard: true, readOnly: false, group: "", tls: false, hasPassword: false,
  }]);
  vi.spyOn(api, "objects").mockResolvedValue(["orders", "products"].map(name =>
    ({ kind: "table", schema: "public", name, parent: null })));
  vi.spyOn(api, "describe").mockImplementation(async (_, table) => table.name === "orders" ? orders : products);
  vi.spyOn(api, "run").mockResolvedValue({ status: "complete", results: [] });
  host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => root.render(<App/>));
  await act(async () => host.querySelector<HTMLButtonElement>(".profile-select")!.click());
  await flush();
  input = host.querySelector("textarea")!;
  return async () => {
    await act(async () => root.unmount());
    host.remove();
  };
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

async function type(sql: string) {
  await act(async () => {
    input.focus();
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, sql);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await flush();
}

async function key(key: string, ctrlKey = false) {
  await act(async () => {
    input.dispatchEvent(new KeyboardEvent("keydown", { key, ctrlKey, bubbles: true, cancelable: true }));
  });
  await flush();
}

it("reuses Explorer metadata for alias suggestions and inserts only the selected column", async () => {
  await act(async () => host.querySelector<HTMLButtonElement>('[aria-label="Expand structure of public.orders"]')!.click());
  expect(api.describe).toHaveBeenCalledTimes(1);
  const sql = "SELECT * FROM public.orders AS o WHERE o.";
  await type(sql);
  expect(options()).toHaveLength(2);
  expect(options().join(" ")).toContain("order_id");
  await type(sql + "am");
  expect(options()).toEqual([expect.stringContaining("amount")]);
  expect(options()[0]).toContain("numeric(12,2)");
  await key("Tab");
  expect(input.value).toBe(sql + '"amount"');
  expect(api.describe).toHaveBeenCalledTimes(1);
  expect(api.run).not.toHaveBeenCalled();
});

it("resolves FROM after the caret on Ctrl+Space and keeps the rest of the statement intact", async () => {
  await type("SELECT o. FROM orders o;");
  const cursor = "SELECT o.".length;
  input.setSelectionRange(cursor, cursor);
  await key(" ", true);
  expect(api.describe).toHaveBeenCalledExactlyOnceWith("local", expect.objectContaining({schema: "public", name: "orders"}));
  expect(options()[0]).toContain("order_id");
  await key("Enter");
  expect(input.value).toBe('SELECT o."order_id" FROM orders o;');
  expect(api.run).not.toHaveBeenCalled();
});

it.each(["escape", "another alias"])("ignores delayed metadata after %s", async action => {
  let resolveOrders!: (data: RelationDetails) => void;
  vi.mocked(api.describe).mockImplementationOnce(() => new Promise(resolve => { resolveOrders = resolve; }));
  const sql = "SELECT * FROM orders o JOIN products p ON ";
  await type(sql + "o.");
  expect(api.describe).toHaveBeenCalledTimes(1);
  if (action === "escape") await key("Escape");
  else await type(sql + "p.");
  await act(async () => resolveOrders(orders));
  await flush();
  if (action === "escape") expect(host.querySelector('[role="listbox"]')).toBeNull();
  else expect(options()).toEqual([expect.stringContaining("product_id")]);
  expect(api.run).not.toHaveBeenCalled();
});

it("only retries a failed catalog load on an explicit request", async () => {
  vi.mocked(api.describe).mockRejectedValueOnce("connection lost");
  const sql = "SELECT * FROM orders o WHERE o.";
  await type(sql);
  expect(host.querySelector(".sql-hint")?.textContent).toContain("retry");
  await type(sql + "am");
  expect(api.describe).toHaveBeenCalledTimes(1);
  await key(" ", true);
  expect(api.describe).toHaveBeenCalledTimes(2);
  expect(options()).toEqual([expect.stringContaining("amount")]);
  expect(api.run).not.toHaveBeenCalled();
});

it("automatically suggests columns before FROM even when typing in the middle of an existing query", async () => {
  const text = "SELECT o. FROM public.orders o JOIN public.products p ON true;";
  await act(async () => {
    input.focus();
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, text);
    input.setSelectionRange(9, 9);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(options()).toHaveLength(2);
  await act(async () => host.querySelectorAll<HTMLElement>('[role="option"]')[1].click());
  expect(input.value).toEqual(text.replace("o.", 'o."amount"'));
});

it("shows only the CTE projection and inserts a quoted output alias over the typed prefix", async () => {
  const sql = 'WITH orders AS (SELECT o.order_id, o.amount AS "Gross Total", round(o.amount, 2) rounded ' +
    "FROM public.orders o) SELECT * FROM orders AS r WHERE r.";
  await type(sql);
  expect(labels()).toEqual(["order_id", "Gross Total", "rounded"]);
  await type(sql + "gr");
  expect(labels()).toEqual(["Gross Total"]);
  await key("Tab");
  expect(input.value).toBe(sql + '"Gross Total"');
  expect(api.run).not.toHaveBeenCalled();
});

it("expands a renamed CTE wildcard through a derived table before FROM", async () => {
  const prefix = "WITH items(id, billed) AS (SELECT o.* FROM public.orders o) SELECT d.";
  const suffix = " FROM (SELECT i.*, p.product_id AS sku FROM items i CROSS JOIN products p) AS d;";
  await type(prefix + suffix);
  input.setSelectionRange(prefix.length, prefix.length);
  await key(" ", true);
  expect(labels()).toEqual(["id", "billed", "sku"]);
  expect(options()[1]).toContain("numeric(12,2)");
  expect(api.describe).toHaveBeenCalledWith("local", expect.objectContaining({ schema: "public", name: "orders" }));
  await key("ArrowDown");
  await key("Enter");
  expect(input.value).toBe(prefix + '"billed"' + suffix);
  expect(api.run).not.toHaveBeenCalled();
});

it("uses an explicit derived column list without describing or running the subquery", async () => {
  await type("SELECT * FROM (SELECT 7 AS internal_id, 'ready' AS state) d(id, label) WHERE d.");
  expect(labels()).toEqual(["id", "label"]);
  expect(api.describe).not.toHaveBeenCalled();
  expect(api.run).not.toHaveBeenCalled();
});

it("keeps suggestions at the right edge when a long CTE scrolls into view after layout", async () => {
  Object.defineProperty(input, "clientWidth", { value: 600 });
  vi.spyOn(HTMLElement.prototype, "offsetLeft", "get").mockImplementation(function (this: HTMLElement) {
    return this.parentElement?.classList.contains("sql-measure") ? 1201 : 0;
  });
  await type("WITH recent AS (SELECT order_id AS id, amount FROM orders) SELECT * FROM recent r WHERE r.");
  expect(labels()).toEqual(["id", "amount"]);
  input.scrollLeft = 600;
  await act(async () => { input.dispatchEvent(new Event("scroll")); });
  expect(labels()).toEqual(["id", "amount"]);
  input.scrollLeft = 0;
  await act(async () => { input.dispatchEvent(new Event("scroll")); });
  expect(labels()).toEqual([]);
});

it("keeps local output aliases when a wildcard lookup fails and retries only the failed table", async () => {
  vi.mocked(api.describe).mockRejectedValueOnce("connection lost");
  const sql = "WITH x AS (SELECT o.*, p.*, 1 AS rank_no FROM orders o CROSS JOIN products p) SELECT * FROM x WHERE x.";
  await type(sql);
  expect(labels()).toEqual(["product_id", "rank_no"]);
  expect(api.describe).toHaveBeenCalledTimes(2);
  await key(" ", true);
  expect(labels()).toEqual(["order_id", "amount", "product_id", "rank_no"]);
  expect(api.describe).toHaveBeenCalledTimes(3);
  expect(api.describe).toHaveBeenLastCalledWith("local", expect.objectContaining({ name: "orders" }));
  expect(host.querySelector('[aria-label="Primary key"]')).toBeNull();
  expect(api.run).not.toHaveBeenCalled();
});
