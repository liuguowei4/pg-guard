// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import type { StatementResult } from "../../api/types";
import { editorResults, StatementResults } from "./StatementResults";

beforeAll(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  // jsdom has no layout. Keep the real grid and result tabs mounted.
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  if (!HTMLElement.prototype.scrollIntoView) {
    HTMLElement.prototype.scrollIntoView = () => {};
    return () => { Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView"); };
  }
});
afterAll(() => { vi.unstubAllGlobals(); });

const update: StatementResult = {
  command: "UPDATE", affected: 0, columns: [], rows: [], editable: null, truncated: false,
};
const one = { ...update, command: "SELECT", columns: ["?column?"], rows: [["1"]] };
const plan = { ...update, command: "EXPLAIN", columns: ["QUERY PLAN"], rows: [["Update on orders"], ["Seq Scan"]] };
const steps = [
  { sql: "SELECT 1/1;", result: one, count: "1 row" },
  { sql: "SELECT 1/1;", result: one, count: "1 row" },
  ...[1019, 1022].map(id => ({
    sql: `UPDATE public.orders SET status = 'paid' WHERE order_id = ${id} AND status = 'pending';`,
    result: update, count: "0 rows affected",
  })),
  { sql: "EXPLAIN UPDATE public.orders SET status = 'paid';", result: plan, count: "2 rows" },
  { sql: "SELECT 1/1;", result: one, count: "1 row" },
  { sql: "SELECT 1;", result: one, count: "1 row" },
  { sql: "SELECT 2;", result: { ...one, rows: [["2"]] }, count: "1 row" },
];
const error = "22012: division by zero";

function batch(failedAt: number | null) {
  const results = steps.map(step => step.result);
  if (failedAt === null) return editorResults({ status: "complete", results });
  const sources = steps.map(({ sql, result }, i) => ({ statement: i + 1, sql, command: result.command }));
  return editorResults({
    status: "failed", results: results.slice(0, failedAt - 1), error,
    failed: { ...sources[failedAt - 1], sql: failedAt === 8 ? "SELECT 2/0;" : "SELECT 1/0;" },
    skipped: sources.slice(failedAt),
  });
}

function Panel({ initial }: { initial: ReturnType<typeof batch> }) {
  const [active, select] = useState(initial.active);
  return <StatementResults results={initial.items} active={active} select={select} failure={initial.failure}
    readOnly onDirtyChange={() => {}} onPreview={async () => { throw Error("Read-only"); }} onApply={async () => {}}/>;
}

it.each([null, 1, 2, 6, 7, 8])("can inspect every tab in an eight-statement batch (failure at %s)", async failedAt => {
  const host = document.createElement("div");
  const root = createRoot(host);
  try {
    await act(() => root.render(<Panel initial={batch(failedAt)}/>));
    const tabs = Array.from(host.querySelectorAll<HTMLButtonElement>('[role="tab"]'));
    expect(tabs).toHaveLength(steps.length);
    expect(tabs[(failedAt ?? steps.length) - 1].getAttribute("aria-selected")).toBe("true");
    expect(host.querySelector('[role="alert"]')?.textContent ?? "").toBe(
      failedAt ? `Statement ${failedAt} failed.` + (failedAt > 1 ? " Changes may have rolled back." : "") : "",
    );
    for (const [index, tab] of tabs.entries()) {
      const number = index + 1;
      const { sql, result, count } = steps[index];
      await act(() => tab.click());
      const panel = host.querySelector('[role="tabpanel"]')!;
      expect(panel.getAttribute("aria-labelledby")).toBe(tab.id);
      expect(tab.getAttribute("aria-selected")).toBe("true");
      expect(tab.firstElementChild?.textContent).toBe(String(number));
      expect(tab.querySelector("strong")?.textContent).toBe(result.command);
      if (number === failedAt) {
        expect(tab.textContent).toContain("Failed");
        expect(panel.textContent).toContain(error);
        expect(panel.querySelector("code")?.textContent).toBe(number === 8 ? "SELECT 2/0;" : "SELECT 1/0;");
      } else if (failedAt && number > failedAt) {
        expect(tab.textContent).toContain("Skipped");
        expect(panel.querySelector("code")?.textContent).toBe(sql);
        expect(panel.textContent).toContain(`when statement ${failedAt} failed. Statement ${number} did not run.`);
        expect(panel.textContent).not.toContain(error);
      } else {
        expect(tab.textContent).toContain(count);
        expect(tab.textContent).not.toMatch(/Failed|Skipped/);
        if (result.command === "UPDATE") {
          expect(panel.textContent).toContain("Statement completed · 0 rows affected");
        } else {
          const cells = Array.from(panel.querySelectorAll("td[aria-readonly]"), cell => cell.textContent);
          expect(cells).toEqual(result.rows.flat());
        }
      }
    }
  } finally {
    await act(() => root.unmount());
  }
});
