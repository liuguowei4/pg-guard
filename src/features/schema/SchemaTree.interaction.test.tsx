// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { DbObject, RelationDetails } from "../../api/types";
import { SchemaTree } from "./SchemaTree";

const orders: DbObject = { schema: "public", name: "orders", kind: "table", parent: null };
const column = { notNull: true, defaultExpression: null, identity: null, generated: false, comment: null };
const details: RelationDetails = {
  comment: "Sales orders",
  columns: [
    { ...column, name: "order_id", dataType: "bigint" },
    { ...column, name: "amount", dataType: "numeric(12,2)", defaultExpression: "0.00" },
  ],
  primaryKey: ["order_id"],
  indexes: [{ name: "orders_pkey", method: "btree", primary: true, unique: true, valid: true,
    definition: "CREATE UNIQUE INDEX orders_pkey ON public.orders USING btree (order_id)" }],
  constraints: [{ name: "positive_amount", kind: "CHECK", definition: "CHECK (amount > 0)", validated: true }],
};
const onOpen = vi.fn();
let host: HTMLElement;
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
  vi.spyOn(api, "describe").mockResolvedValue(details);
  onOpen.mockClear();
  host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => root.render(<SchemaTree profileId="local" objects={[orders]} filter="orders"
    onOpen={onOpen} selected={null} disabled={false}/>));
  return async () => {
    await act(async () => root.unmount());
    host.remove();
  };
});
afterEach(() => { vi.restoreAllMocks(); });

async function click(label: string, scope = "nav") {
  const button = Array.from(host.querySelectorAll<HTMLButtonElement>(scope + " button"))
    .find(b => b.getAttribute("aria-label") === label || b.title === label || b.textContent?.trim().startsWith(label));
  expect(button, label).toBeDefined();
  await act(async () => button!.click());
}

it("loads structure only on demand and keeps browsing rows a separate action", async () => {
  expect(api.describe).not.toHaveBeenCalled();
  await click("Expand structure of public.orders");
  expect(host.textContent).toContain("order_id");
  expect(host.textContent).toContain("numeric(12,2)");
  expect(host.querySelector('[aria-label="Primary key"], [title="Primary key"]')).not.toBeNull();
  await click("Indexes");
  expect(host.textContent).toContain("orders_pkey");
  await click("Constraints");
  expect(host.textContent).toContain("positive_amount");
  expect(api.describe).toHaveBeenCalledExactlyOnceWith("local", expect.objectContaining({ schema: "public", name: "orders" }));
  expect(onOpen).not.toHaveBeenCalled();
  await click("public.orders");
  expect(onOpen).toHaveBeenCalledExactlyOnceWith(orders);
});

it("shares metadata with the inspector and refreshes both views together", async () => {
  await click("Expand structure of public.orders");
  await click("View structure of public.orders");
  const dialog = host.querySelector("dialog")!;
  expect(dialog.open).toBe(true);
  expect(dialog.textContent).toContain("0.00");
  await click("Indexes", "dialog");
  expect(dialog.textContent).toContain(details.indexes[0].definition);
  await click("Constraints", "dialog");
  expect(dialog.textContent).toContain(details.constraints[0].definition);
  expect(api.describe).toHaveBeenCalledTimes(1);
  vi.mocked(api.describe).mockResolvedValueOnce({ ...details, columns: [details.columns[0]] });
  await click("Refresh structure", "dialog");
  expect(api.describe).toHaveBeenCalledTimes(2);
  await click("Close structure", "dialog");
  expect(host.querySelector("dialog")).toBeNull();
  expect(host.textContent).not.toContain("numeric(12,2)");
  expect(onOpen).not.toHaveBeenCalled();
});

it("allows retry after a failed catalog read", async () => {
  vi.mocked(api.describe).mockRejectedValueOnce("Catalog unavailable");
  await click("Expand structure of public.orders");
  expect(host.textContent).toContain("Catalog unavailable");
  await click("Retry");
  expect(host.textContent).not.toContain("Catalog unavailable");
  expect(host.textContent).toContain("order_id");
  expect(api.describe).toHaveBeenCalledTimes(2);
});

it("focuses the clicked column and filters locally by PostgreSQL type", async () => {
  await click("Expand structure of public.orders");
  await click("amount");
  expect(host.querySelector('dialog tr[aria-current="true"]')?.textContent).toContain("amount");
  const input = host.querySelector<HTMLInputElement>('input[aria-label="Filter columns"]')!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "NUMERIC");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(host.querySelectorAll("dialog tbody tr")).toHaveLength(1);
  expect(host.querySelector("dialog tbody")?.textContent).toContain("amount");
  expect(api.describe).toHaveBeenCalledTimes(1);
});

it("copies escaped identifiers and exact index SQL without opening rows", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  try {
    vi.mocked(api.describe).mockResolvedValueOnce({
      ...details, columns: [{ ...details.columns[1], name: 'amount "USD"' }],
    });
    await click("View structure of public.orders");
    await click("Copy qualified name", "dialog");
    await click('Copy column name amount "USD"', "dialog");
    await click("Indexes", "dialog");
    await click("Copy definition of orders_pkey", "dialog");
    expect(writeText.mock.calls).toEqual([
      ['"public"."orders"'], ['"amount ""USD"""'], [details.indexes[0].definition],
    ]);
    expect(onOpen).not.toHaveBeenCalled();
  } finally {
    Reflect.deleteProperty(navigator, "clipboard");
  }
});
