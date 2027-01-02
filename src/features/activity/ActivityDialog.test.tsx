// @vitest-environment jsdom
import { act, StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { ActivitySnapshot, Profile } from "../../api/types";
import { ActivityDialog } from "./ActivityDialog";

const profile: Profile = {
  id: "test", name: "Demo", user: "reader", database: "shop", environment: "Prod", readOnly: true,
  host: "localhost", port: 5432, group: "", guard: true, tls: false, hasPassword: false,
};
const waiter = {
  pid: 12, state: "active", waitType: "Lock", waitEvent: "transactionid", blockers: [11], queryMs: 3900,
  transactionMs: 6500, user: "api", application: "order API", sql: null,
};
const snapshot: ActivitySnapshot = {
  limited: false, truncated: false,
  sessions: [waiter, { ...waiter, pid: 11, state: "idle in transaction", application: "PG Guard", queryMs: null,
    waitType: "Client", waitEvent: "ClientRead", blockers: [], transactionMs: 71000 }],
};

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const close = vi.fn();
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
beforeEach(() => {
  close.mockClear();
  vi.spyOn(api, "activity").mockResolvedValue(snapshot);
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const open = async (focusPid?: number) => act(async () => {
  root.render(<StrictMode><ActivityDialog profile={profile} focusPid={focusPid}
    review={!!focusPid} onClose={close}/></StrictMode>);
});
const click = async (selector: string) => act(async () => host.querySelector<HTMLElement>(selector)!.click());
const advance = async (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const pids = () => Array.from(host.querySelectorAll("tbody button"), b => b.textContent);
const sqlToggle = ".activity-tools input[type=checkbox]";

it("uses the risk PID, shows downstream waiters and keeps the graph when filtered", async () => {
  await open(11);
  expect(api.activity).toHaveBeenCalledExactlyOnceWith("test", false);
  expect(host.textContent).toContain("rollback countdown continues");
  expect(host.textContent).toContain("Directly blocking 1");
  expect(host.querySelector("tr[aria-current] button")?.textContent).toBe("11");
  await click(".activity-filters button:nth-child(3)");
  expect(pids()).toEqual(["12"]);
  await click(".activity-chain button");
  expect(pids()).toEqual(["12", "11"]);
  expect(host.querySelector(".activity-detail strong")?.textContent).toBe("PID 11");
  await click(".activity-filters button:nth-child(6)");
  expect(pids()).toEqual(["11"]);
  await click(".activity-filters button:nth-child(5)");
  expect(pids()).toEqual(["12"]);
  await click(".activity-banner button");
  expect(close).toHaveBeenCalledOnce();
});

it("shows limited visibility and searches sessions without loading SQL", async () => {
  vi.mocked(api.activity).mockResolvedValue({ limited: true, truncated: true, sessions: [
    { ...waiter, state: null, queryMs: null, transactionMs: null, waitType: null, waitEvent: null, blockers: [] },
  ] });
  await open();
  expect(host.textContent).toContain("Session limit reached");
  expect(host.textContent).toContain("Restricted");
  expect(host.textContent).toContain("partial snapshot");
  expect(host.querySelector(".activity-filters button:nth-child(2) b")?.textContent).toBe("—");
  const input = host.querySelector<HTMLInputElement>("input[type=search]")!;
  for (const value of ["absent", "API", "12"]) {
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(pids()).toEqual(value === "absent" ? [] : ["12"]);
  }
  expect(api.activity).toHaveBeenCalledOnce();
});

it("discards in-flight SQL after opt-out, serializes loads and clears previews immediately", async () => {
  await open();
  let resolve!: (value: ActivitySnapshot) => void;
  const preview = { ...snapshot, sessions: [{ ...waiter, sql: "SELECT 'private'" }] };
  vi.mocked(api.activity).mockImplementationOnce(() => new Promise(done => { resolve = done; }));
  await click(sqlToggle);
  expect(api.activity).toHaveBeenLastCalledWith("test", true);
  await click(sqlToggle);
  expect(api.activity).toHaveBeenCalledTimes(2);
  await act(async () => resolve(preview));
  expect(api.activity).toHaveBeenLastCalledWith("test", false);
  expect(host.textContent).not.toContain("private");
  vi.mocked(api.activity).mockResolvedValueOnce(preview);
  await click(sqlToggle);
  expect(host.querySelector("pre")?.textContent).toBe("SELECT 'private'");
  await click(sqlToggle);
  expect(host.querySelector("pre")).toBeNull();
});

it("does not poll by default, while hidden, while busy or after unmount", async () => {
  vi.useFakeTimers();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
  await open();
  await advance(10000);
  expect(api.activity).toHaveBeenCalledTimes(1);
  await click("header input");
  hidden.mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  await advance(10000);
  expect(api.activity).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event("visibilitychange"));
  let resolve!: (value: ActivitySnapshot) => void;
  vi.mocked(api.activity).mockImplementationOnce(() => new Promise(done => { resolve = done; }));
  await advance(5000);
  await advance(20000);
  expect(api.activity).toHaveBeenCalledTimes(2);
  await act(async () => resolve(snapshot));
  await act(async () => root.render(null));
  await advance(20000);
  expect(api.activity).toHaveBeenCalledTimes(2);
});

it("labels a stale snapshot, retries and avoids switching to a different PID after a session ends", async () => {
  await open(11);
  vi.mocked(api.activity).mockRejectedValueOnce("Database offline");
  await click(".activity-refresh");
  expect(host.querySelector('[role="alert"]')?.textContent).toContain("older snapshot. Database offline");
  expect(pids()).toHaveLength(2);
  vi.mocked(api.activity).mockResolvedValueOnce({ ...snapshot, sessions: [waiter] });
  await click(".activity-refresh");
  expect(host.querySelector('[role="alert"]')).toBeNull();
  expect(host.textContent).toContain("PID 11 is outside the current view");
  expect(host.querySelector(".activity-detail")).toBeNull();
});
