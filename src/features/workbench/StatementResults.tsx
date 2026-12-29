import { useEffect, useId, useRef, type ComponentProps, type KeyboardEvent } from "react";
import { ChevronRight, CircleAlert, CircleMinus, CircleX } from "lucide-react";
import type { Outcome, ResultItem, StatementResult } from "../../api/types";
import { ResultGrid } from "../grid/ResultGrid";

export function editorResults(response: Exclude<Outcome, { status: "warning" }>) {
  const items: ResultItem[] = [...response.results];
  let active = items.length - 1;
  if (response.status === "failed" && response.failed) {
    // A parse error can leave skipped statements on either side of the failure.
    for (const source of response.skipped) items.push({ ...source, status: "skipped" });
    active = response.failed.statement - 1;
    items.splice(active, 0, { ...response.failed, status: "failed" });
  }
  return { items, active, failure: response.status === "failed" ? response.error : undefined };
}

export function StatementStatus({ status }: { status: "failed" | "skipped" }) {
  return status === "failed"
    ? <span className="failed-status"><CircleX size={13} aria-hidden="true"/>Failed</span>
    : <span className="skipped-status"><CircleMinus size={13} aria-hidden="true"/>Skipped</span>;
}

export function resultCount(result: StatementResult) {
  const write = ["INSERT", "UPDATE", "DELETE", "MERGE"].includes(result.command ?? "");
  // PostgreSQL omits counts on commands such as TRUNCATE. The driver's
  // zero in that case tells us nothing about the number of rows removed.
  if (!write && !result.columns.length && result.affected === 0) return "Row count unavailable";
  const affected = write || !result.columns.length;
  const count = affected ? result.affected : result.rows.length;
  const unit = count === 1 ? "row" : "rows";
  const suffix = affected ? " affected" : result.truncated ? " loaded" : "";
  return count.toLocaleString() + " " + unit + suffix;
}

type Props = Omit<ComponentProps<typeof ResultGrid>, "result" | "summary"> & {
  results: ResultItem[];
  active: number;
  select: (index: number) => void;
  failure?: string;
  rolledBack?: boolean;
};

export function StatementResults({ results, active, select, failure, rolledBack, ...grid }: Props) {
  const id = useId();
  const selected = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    selected.current?.scrollIntoView({ block: "nearest" });
  }, [active]);

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    const last = results.length - 1;
    let index: number;
    switch (event.key) {
      case "ArrowDown": index = active === last ? 0 : active + 1; break;
      case "ArrowUp": index = active === 0 ? last : active - 1; break;
      case "Home": index = 0; break;
      case "End": index = last; break;
      default: return;
    }
    event.preventDefault();
    select(index);
    const tab = event.currentTarget.children[index] as HTMLButtonElement;
    tab.focus();
  }

  // Mount only the selected grid. Its scroll, cell selection and clipboard
  // feedback belong to this statement, even when two results look identical.
  const current = results[active];
  const failed = results.find(item => "status" in item && item.status === "failed");
  const failedNumber = failed && "sql" in failed ? failed.statement : null;
  const hasCompleted = !("sql" in results[0]);
  const view = "status" in current ? (
    <section className="statement-detail" aria-label={current.status === "failed" ? "Failed statement details" : "Skipped statement details"}>
      {current.status === "failed" ? <>
        <h3>PostgreSQL error</h3>
        <pre className="failure-message">{failure}</pre>
        <h3>Failed SQL</h3>
      </> : <>
        <h3>Reason for skipping</h3>
        <p className="skip-reason">{!hasCompleted && failedNumber && failedNumber > 1
          ? `PostgreSQL rejected the batch before execution because of an error in statement ${failedNumber}.`
          : `PostgreSQL stopped the batch when statement ${failedNumber} failed. Statement ${current.statement} did not run.`}</p>
        <h3>Skipped SQL</h3>
      </>}
      <pre><code>{current.sql}</code></pre>
    </section>
  ) : <ResultGrid key={active} result={current} summary={resultCount(current)} {...grid}/>;
  if (results.length === 1 && !failure) return view;

  return <div className="statement-results">
    {failure && <div className="query-error" role="alert">
      <CircleAlert size={17}/>
      <div>
        <strong>{failedNumber ? `Statement ${failedNumber} failed.` : `Batch stopped after statement ${results.length}.`}</strong>
        {rolledBack ? " Transaction rolled back." : hasCompleted && " Changes may have rolled back."}
        {!failedNumber && <pre>{failure}</pre>}
      </div>
    </div>}
    <div className="statement-body">
      <div className="statement-list" role="tablist" aria-label="Statement results"
        aria-orientation="vertical" onKeyDown={navigate}>
        {results.map((result, index) => <button key={index} role="tab" id={id + "-tab-" + index}
          className={"status" in result ? result.status + "-tab" : undefined}
          aria-selected={active === index} aria-controls={id} tabIndex={active === index ? 0 : -1}
          ref={active === index ? selected : null} onClick={() => select(index)}>
          <span className="statement-number">{"sql" in result ? result.statement : index + 1}</span>
          <span className="statement-summary">
            <strong>{result.command ?? "Statement"}</strong>
            {"status" in result ?
              <StatementStatus status={result.status}/> :
              <>
                <span>{resultCount(result)}</span>
                {result.truncated && <small>Display limit reached</small>}
              </>}
          </span>
          {active === index && <ChevronRight size={15} aria-hidden="true"/>}
        </button>)}
      </div>
      <div key={active} className="statement-view" role="tabpanel" id={id} aria-labelledby={id + "-tab-" + active}>
        {view}
      </div>
    </div>
  </div>;
}
