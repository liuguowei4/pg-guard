// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { getVersion } from "@tauri-apps/api/app";
import { permissions } from "../../../src-tauri/capabilities/main.json";
import { version } from "../../../src-tauri/tauri.conf.json";
import App from "../../App";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn() }));
vi.mock("../../api/client", () => ({ desktop: true, api: { list: async () => [] } }));

let host: HTMLElement;
let trigger: HTMLButtonElement;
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
  vi.mocked(getVersion).mockReset().mockResolvedValue("1.2.3");
  host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => root.render(<App/>));
  trigger = host.querySelector<HTMLButtonElement>('.brand button[aria-haspopup="dialog"]')!;
  return async () => {
    await act(async () => root.unmount());
    host.remove();
  };
});

it("opens on demand, reads the installed version and leaves the editor mounted on close", async () => {
  const editor = host.querySelector("textarea")!;
  expect(getVersion).not.toHaveBeenCalled();
  expect(host.querySelector("dialog")).toBeNull();
  await act(async () => trigger.click());
  const dialog = host.querySelector("dialog")!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector("h2")?.textContent).toContain("About PG Guard v1.2.3");
  await act(async () => { dialog.dispatchEvent(new Event("cancel")); });
  expect(host.querySelector("dialog")).toBeNull();
  await act(async () => trigger.click());
  await act(async () => host.querySelector<HTMLButtonElement>("dialog footer button")!.click());
  expect(host.querySelector("dialog")).toBeNull();
  expect(host.querySelector("textarea")).toBe(editor);
});

it("keeps the configured version available offline and limits browser access to the four project links", async () => {
  vi.mocked(getVersion).mockRejectedValueOnce(new Error("Version unavailable"));
  await act(async () => trigger.click());
  expect(host.querySelector("dialog h2")?.textContent).toContain("v" + version);
  const links = Array.from(host.querySelectorAll<HTMLAnchorElement>("dialog a"));
  const urls = [
    "https://liuguowei4.github.io/pg-guard/",
    "https://liuguowei4.github.io/pg-guard/zh/",
    "https://github.com/liuguowei4/pg-guard",
    "https://github.com/liuguowei4/pg-guard/releases",
  ];
  expect(links.map(link => link.href)).toEqual(urls);
  expect(links.every(link => link.target === "_blank" && link.relList.contains("noopener"))).toBe(true);
  expect(permissions).toContain("core:app:allow-version");
  expect(permissions.filter(p => (typeof p === "string" ? p : p.identifier).startsWith("opener:")))
    .toEqual([{ identifier: "opener:allow-open-url", allow: urls.map(url => ({ url })) }]);
  await act(async () => host.querySelector<HTMLButtonElement>("dialog header button")!.click());
  expect(host.querySelector("dialog")).toBeNull();
});
