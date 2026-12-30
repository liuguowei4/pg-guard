// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { Profile } from "../../api/types";
import { ConnectionDialog } from "./ConnectionDialog";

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

it("locks legacy writable Prod profiles and validates the three row thresholds before saving", async () => {
  const legacy: Profile = {
    id: "id", name: "Store", host: "localhost", port: 5432, database: "postgres", user: "demo",
    environment: "Prod", group: "", guard: false, readOnly: false, tls: false, hasPassword: false,
  };
  const save = vi.fn();
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  try {
    await act(async () => root.render(<ConnectionDialog initial={legacy} onClose={() => {}}
      onSave={save} onDelete={vi.fn()} onTest={vi.fn()}/>));
    const [, guard, readOnly] = host.querySelectorAll<HTMLInputElement>(".connection-options input");
    expect([guard.checked, guard.disabled, readOnly.checked, readOnly.disabled]).toEqual([true, true, true, true]);
    const limits = Array.from(host.querySelectorAll<HTMLInputElement>(".connection-limits input"));
    expect(limits.map(field => field.valueAsNumber)).toEqual([10, 100, 1000]);
    const setLimit = async (index: number, value: string) => act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(limits[index], value);
      limits[index].dispatchEvent(new Event("input", {bubbles: true}));
    });
    const submit = async () => act(async () => host.querySelector<HTMLButtonElement>(".connection-primary")!.click());
    await setLimit(1, "5");
    await submit();
    expect(save).not.toHaveBeenCalled();
    expect(host.querySelector(".connection-limits [role=alert]")).not.toBeNull();
    await setLimit(0, "0");
    await setLimit(2, "5");
    await submit();
    expect(save).toHaveBeenCalledExactlyOnceWith({
      ...legacy, guard: true, readOnly: true, thresholds: { notice: 0, confirm: 5, transaction: 5 },
    }, null);
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});
