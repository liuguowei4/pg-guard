import { useEffect, useRef, type ReactNode } from "react";
import { TriangleAlert, Undo2 } from "lucide-react";
import type { Outcome, Profile, Warning } from "../../api/types";

export type Review = Extract<Outcome, {status: "warning"}> & { sql: string; transaction: boolean };

export function ReviewDialog({profile, title, close, children}: {
  profile: Profile; title: string; close: () => void; children: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);
  return <dialog className="sql-review" ref={dialog}
    onCancel={e => { e.preventDefault(); close(); }} aria-labelledby="review-title">
    <h2 id="review-title"><TriangleAlert size={19}/>{title}</h2>
    <div className="destination"><small className={profile.environment}>{profile.environment}</small>
      <strong>{profile.name}</strong> {profile.user}@{profile.host}:{profile.port}/{profile.database}</div>
    {children}
  </dialog>;
}

export function ReviewSql({profile, review, close, confirm}: {
  profile: Profile; review: Review; close: () => void; confirm: (transaction: boolean) => void;
}) {
  const managed = review.transaction || review.requiredTransaction || profile.environment === "Prod";
  const estimates = new Map(review.estimates.map(e => [e.statement, e]));
  const messages = new Map<number, Warning[]>();
  for (const warning of review.warnings) {
    const list = messages.get(warning.statement) ?? [];
    list.push(warning);
    messages.set(warning.statement, list);
  }
  return <ReviewDialog profile={profile} title="Review high-risk SQL" close={close}>
    <ul className="impact-list">{Array.from(messages, ([statement, list]) => {
      const estimate = estimates.get(statement);
      const rows = estimate?.rows;
      return <li key={statement}>
        <div><strong>{list.some(w => w.code === "UNPARSED_SQL") ? "Batch" : "Statement " + statement}</strong>
          <span className="estimate">{rows == null ? "Estimate unavailable" :
            "Estimated impact · " + rows.toLocaleString() + (rows === 1 ? " row" : " rows")}</span></div>
        {list.map(w => w.message).join(" ")}
        {estimate?.reason && <small>{estimate.reason}</small>}
      </li>;
    })}</ul>
    {!!review.notices?.length && <div className="impact-notices" role="status">
      {review.notices.map((item, index) => <div key={index}>{item.message}</div>)}
    </div>}
    <p>Estimates can be inaccurate. They may exclude triggers, cascades and changes from earlier statements.</p>
    <pre>{review.sql}</pre>
    {review.canTransact && <p>{managed ? <strong>Transaction review required. </strong> :
      "Run in a transaction to review results before committing. "}Locks may be held until you decide.
      Rolling back cannot undo sequence advances or external effects.</p>}
    {managed && !review.canTransact && <p role="alert">This batch cannot run in a managed transaction. Edit the SQL to continue.</p>}
    {!managed && <p><strong>Run on {profile.environment}</strong> can permanently change data immediately.</p>}
    <footer>
      <button autoFocus onClick={close}>Cancel</button>
      {review.canTransact && <button className="primary" onClick={() => confirm(true)}>
        <Undo2 size={15}/>Run in transaction</button>}
      {!managed && <button className="danger" onClick={() => confirm(false)}>Run on {profile.environment}</button>}
    </footer>
  </ReviewDialog>;
}
