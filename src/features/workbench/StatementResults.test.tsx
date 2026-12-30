import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { ResultItem, StatementResult } from "../../api/types";
import { editorResults, resultCount, StatementResults } from "./StatementResults";

const update: StatementResult = {
  command: "UPDATE", affected: 0, columns: [], rows: [], editable: null, truncated: false,
};
const plan = { ...update, command: "EXPLAIN", columns: ["QUERY PLAN"], rows: [["Update on orders"], ["Seq Scan"]] };

function render(results: ResultItem[], active: number, failure?: string) {
  return renderToStaticMarkup(
    <StatementResults results={results} active={active} select={() => {}} failure={failure}
      readOnly={false} onDirtyChange={() => {}} onPreview={async () => { throw Error("No grid edits"); }} onApply={async () => {}}/>,
  );
}

it("keeps both affected counts visible alongside the selected plan", () => {
  const items = [update, update, plan];
  const html = render(items, 2);
  expect(html.match(/role="tab"/g)).toHaveLength(3);
  expect(html.match(/0 rows affected/g)).toHaveLength(2);
  expect(html).toContain("2 rows");
  expect(html).toContain("QUERY PLAN");
  expect(html).toContain("Seq Scan");
  expect(html).toContain("Copy JSON");
  const first = render(items, 0);
  expect(first).toContain("Statement completed · 0 rows affected");
  expect(first).not.toContain("QUERY PLAN");
  expect(first).not.toContain("Copy JSON");
});

it("distinguishes empty row sets, truncated reads and RETURNING counts", () => {
  const empty = { ...plan, command: "SELECT", rows: [] };
  const html = render([empty, plan], 0);
  expect(html).toContain("No rows returned");
  expect(html).toContain(">0 rows<");
  expect(html).not.toContain("Seq Scan");
  expect(resultCount({ ...plan, truncated: true })).toBe("2 rows loaded");
  expect(resultCount({ ...plan, command: "UPDATE", affected: 1 })).toBe("1 row affected");
});

it("distinguishes missing command counts from a real zero-row write", () => {
  for (const command of ["TRUNCATE", "DROP", "ALTER", "CREATE", "CALL", null]) {
    const ddl = { ...update, command };
    expect(resultCount(ddl)).toBe("Row count unavailable");
    expect(render([ddl], 0)).toContain("Statement completed · Row count unavailable");
    expect(render([ddl, plan], 1)).not.toContain("0 rows affected");
  }
  for (const command of ["INSERT", "UPDATE", "DELETE", "MERGE"]) {
    expect(resultCount({ ...update, command })).toBe("0 rows affected");
  }
});

it("shows a partial failure without implying a commit and keeps single results compact", () => {
  const html = render([{ ...update, affected: 1 }], 0, "22012: division by zero");
  expect(html).toContain("1 row affected");
  expect(html).toContain("Changes may have rolled back");
  expect(html).toContain("22012: division by zero");
  expect(render([plan], 0)).not.toContain("tablist");
});

it("lists the failed EXPLAIN alongside both updates and shows only its SQL and error on selection", () => {
  const failed = { statement: 3, command: "EXPLAIN", sql: "EXPLAIN DELETE FROM public.orders;" };
  const error = "42501: permission denied for table orders";
  const { items, active } = editorResults({ status: "failed", results: [update, update], failed, skipped: [], error });
  expect(active).toBe(2);
  const html = render(items, 2, error);
  expect(html.match(/role="tab"/g)).toHaveLength(3);
  expect(html.match(/0 rows affected/g)).toHaveLength(2);
  expect(html).toContain("Statement 3 failed.");
  expect(html).toContain(">EXPLAIN<");
  expect(html).toContain(">Failed<");
  expect(html).toContain(failed.sql);
  expect(html).toContain(error);
  expect(html).not.toContain("Statement completed");
  expect(html).not.toContain("Copy CSV");
  for (const active of [0, 1]) {
    const earlier = render(items, active, error);
    expect(earlier).toContain("Statement completed · 0 rows affected");
    expect(earlier).toContain("Changes may have rolled back");
    expect(earlier).not.toContain(failed.sql);
  }
});

it("selects the failure and gives the skipped SELECT its own SQL and reason without a row count", () => {
  const failed = { statement: 3, command: "EXPLAIN", sql: "EXPLAIN DELETE FROM public.orders;" };
  const skipped = [{ statement: 4, command: "SELECT", sql: "SELECT 1;" }];
  const error = "42501: permission denied for table orders";
  const batch = editorResults({ status: "failed", results: [update, update], failed, skipped, error });
  expect(batch.active).toBe(2);
  const initial = render(batch.items, batch.active, batch.failure);
  expect(initial.match(/role="tab"/g)).toHaveLength(4);
  expect(initial).toContain(failed.sql);
  expect(initial).toContain(error);
  expect(initial).toContain(">Skipped<");
  expect(initial).not.toContain("SELECT 1;");
  const last = render(batch.items, 3, batch.failure);
  expect(last.match(/0 rows affected/g)).toHaveLength(2);
  expect(last).toContain("Statement 3 failed.");
  expect(last).toContain(">Failed<");
  expect(last).toContain(">SELECT<");
  expect(last).toContain("when statement 3 failed. Statement 4 did not run.");
  expect(last).toContain("SELECT 1;");
  expect(last).not.toContain(failed.sql);
  expect(last).not.toContain(error);
  expect(last).not.toContain("Copy CSV");
  expect(last).not.toContain("No rows returned");
});

it("orders skipped statements around a parse error when nothing ran", () => {
  const failed = { statement: 2, command: null, sql: "SELEC 2;" };
  const skipped = [
    { statement: 1, command: null, sql: "SELECT 1;" },
    { statement: 3, command: null, sql: "SELECT 3;" },
  ];
  const { items, active, failure } = editorResults({
    status: "failed", results: [], failed, skipped, error: "42601: syntax error",
  });
  expect(active).toBe(1);
  const html = render(items, active, failure);
  expect(html).toContain("Statement 2 failed.");
  expect(html).toContain(failed.sql);
  expect(html).toContain('class="statement-number">2<');
  expect(html).not.toContain("rows affected");
  expect(html).not.toContain("rolled back");
  expect(html.match(/>Skipped</g)).toHaveLength(2);
  expect(render(items, 0, failure)).toContain("SELECT 1;");
  expect(render(items, 2, failure)).toContain("SELECT 3;");
  expect(render(items, 0, failure)).toContain("before execution because of an error in statement 2");
});

it("does not invent skipped statements when only a batch error is known", () => {
  const { items, active, failure } = editorResults({
    status: "failed", results: [update], failed: null, skipped: [], error: "Connection closed",
  });
  const html = render(items, active, failure);
  expect(html).toContain("Connection closed");
  expect(html).toContain("Statement completed · 0 rows affected");
  expect(html).not.toContain("Skipped");
});
