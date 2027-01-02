// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import type { ImpactRow } from "../../api/types";
import { hasUnderestimate, ImpactComparison } from "./ImpactComparison";

function update(statement: number, estimated: number | null, actual: number | null): ImpactRow {
  return { statement, command: "UPDATE", estimated, actual, partial: false, reason: null };
}

afterEach(() => vi.unstubAllGlobals());

it("skips read-only results and reports the distinct keys in a draft preview", () => {
  expect(renderToStaticMarkup(<ImpactComparison/>)).toBe("");
  expect(renderToStaticMarkup(<ImpactComparison rows={[]}/>)).toBe("");
  const html = renderToStaticMarkup(<ImpactComparison rows={[{ ...update(1, 2, 2), command: "Draft Diff" }]}/>);
  expect(html).toContain("Draft Diff");
  expect(html).toContain("Previewed <b>2</b>");
  expect(html).toContain("Difference <b>0</b>");
});

it("flags a significant underestimate even when other statements cancel the difference", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const host = document.createElement("div");
  const root = createRoot(host);
  const rows = [update(2, 120, 60), update(4, 50, 110), update(5, 1, 0)];
  expect(hasUnderestimate(rows)).toBe(true);
  try {
    await act(() => root.render(<ImpactComparison rows={rows}/>));
    const button = host.querySelector("button")!;
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(button.textContent).toContain("Estimated 171");
    expect(button.textContent).toContain("Actual 170");
    expect(button.textContent).toContain("Difference -1");
    expect(button.textContent).toContain("#4 Above estimate");
    await act(() => button.click());
    const cells = Array.from(host.querySelectorAll("tbody tr"), tr =>
      Array.from(tr.querySelectorAll("th,td"), cell => cell.textContent));
    expect(cells).toEqual([
      ["#2 UPDATE", "120", "60", "-60"],
      ["#4 UPDATE", "50", "110", "+60"],
      ["#5 UPDATE", "1", "0", "-1"],
    ]);
    await act(() => button.click());
    expect(host.querySelector("table")).toBeNull();
  } finally {
    await act(() => root.unmount());
  }
});

it("does not infer zero or a delta from missing or partial counts", () => {
  const unavailable = [update(2, null, 0), update(4, 50, null)];
  const html = renderToStaticMarkup(<ImpactComparison rows={unavailable}/>);
  expect(html).toContain("Estimated <b>Unknown</b>");
  expect(html).toContain("Actual <b>Unknown</b>");
  expect(html).toContain("Difference <b>—</b>");
  const partial = [{ ...update(1, 3, 200), partial: true }];
  expect(hasUnderestimate(unavailable)).toBe(false);
  expect(hasUnderestimate(partial)).toBe(false);
  expect(renderToStaticMarkup(<ImpactComparison rows={partial}/>)).toContain("200 reported");
});

it("checks a complete total as well as each statement, with absolute and relative floors", () => {
  expect(hasUnderestimate([update(1, 0, 9)])).toBe(false);
  expect(hasUnderestimate([update(1, 0, 10)])).toBe(true);
  expect(hasUnderestimate([update(1, 20, 29)])).toBe(false);
  expect(hasUnderestimate([update(1, 20, 30)])).toBe(true);
  expect(hasUnderestimate([update(1, 800, 899)])).toBe(false);
  expect(hasUnderestimate([update(1, 800, 900)])).toBe(true);
  expect(hasUnderestimate([update(1, 8, 13), update(2, 10, 15)])).toBe(true);
});
