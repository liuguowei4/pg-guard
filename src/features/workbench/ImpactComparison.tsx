import { useId, useState } from "react";
import { ChevronDown, TriangleAlert } from "lucide-react";
import type { ImpactRow } from "../../api/types";
import "./impact-comparison.css";

type Counts = Pick<ImpactRow, "estimated" | "actual" | "partial">;

function difference({ estimated, actual, partial }: Counts) {
  if (partial || estimated == null || actual == null) return null;
  return actual - estimated;
}

// A visual cue only. The server enforces the profile's absolute thresholds.
function exceedsEstimate(counts: Counts) {
  const delta = difference(counts);
  return delta !== null && counts.estimated !== null &&
    (delta >= 100 || (delta >= 10 && delta >= counts.estimated / 2));
}

function total(rows: ImpactRow[]): Counts {
  // Keep a missing estimate or command tag distinct from a reported zero.
  const sum = (key: "estimated" | "actual") => {
    let value = 0;
    for (const row of rows) {
      const count = row[key];
      if (count == null || !Number.isSafeInteger(value + count)) return null;
      value += count;
    }
    return value;
  };
  return { estimated: sum("estimated"), actual: sum("actual"), partial: rows.some(row => row.partial) };
}

export function hasUnderestimate(rows: ImpactRow[]) {
  return rows.some(exceedsEstimate) || exceedsEstimate(total(rows));
}

function count(n: number | null) {
  return n == null ? "Unknown" : n.toLocaleString();
}

function actual({ actual, partial }: Counts) {
  return count(actual) + (actual != null && partial ? " reported" : "");
}

function deltaText(row: Counts) {
  const delta = difference(row);
  return delta == null ? "—" : (delta > 0 ? "+" : "") + delta.toLocaleString();
}

function label(row: ImpactRow) {
  if (row.command === "Draft Diff") return row.command;
  return "#" + row.statement + " " + (row.command === "SELECT" && row.partial ? "Writable CTE" : row.command);
}

function explanation(row: ImpactRow) {
  if (row.partial) return "The outer command does not report every write.";
  if (row.actual == null) return "PostgreSQL did not report a write count.";
  return row.reason;
}

export function ImpactComparison({ rows }: { rows?: ImpactRow[] }) {
  const [expanded, setExpanded] = useState(false);
  const id = useId();
  if (!rows?.length) return null;
  const all = total(rows);
  const warning = rows.find(exceedsEstimate);
  const high = warning || exceedsEstimate(all);
  const firstColumn = rows[0].command === "Draft Diff" ? "Previewed" : "Estimated";
  return <section className="impact-comparison" aria-label="Row impact">
    <button type="button" className="impact-summary" aria-expanded={expanded} aria-controls={id}
      onClick={() => setExpanded(!expanded)}>
      <ChevronDown aria-hidden="true" size={15}/>
      <strong>{rows.length === 1 ? label(rows[0]) : "Batch · " + rows.length + " writes"}</strong>
      <span>{firstColumn} <b>{count(all.estimated)}</b></span>
      <span>Actual <b>{actual(all)}</b></span>
      <span>Difference <b>{deltaText(all)}</b></span>
      {high && <strong className="impact-alert" title="At least 100 extra rows, or at least 10 extra rows and 50% above the estimate.">
        <TriangleAlert size={13} aria-hidden="true"/>
        {warning && rows.length > 1 && "#" + warning.statement + " "}Above estimate
      </strong>}
      {all.partial && <strong className="impact-incomplete">Partial count</strong>}
    </button>
    <div className="impact-breakdown" id={id} hidden={!expanded}>
      {expanded && <table aria-label="Estimated and actual rows by statement">
        <thead><tr><th>Statement</th><th>{firstColumn}</th><th>Actual</th><th>Difference</th></tr></thead>
        <tbody>{rows.map(row => {
          const note = explanation(row);
          return <tr key={row.statement}>
            <th scope="row">{label(row)}{note && <small>{note}</small>}</th>
            <td>{count(row.estimated)}</td>
            <td>{actual(row)}</td>
            <td>{exceedsEstimate(row)
              ? <strong className="impact-alert"><TriangleAlert size={12} aria-label="Above estimate"/>{deltaText(row)}</strong>
              : deltaText(row)}</td>
          </tr>;
        })}</tbody>
      </table>}
    </div>
  </section>;
}
