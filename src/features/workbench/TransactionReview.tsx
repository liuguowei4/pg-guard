import { useEffect, useRef, useState } from "react";
import { Clock3, Undo2 } from "lucide-react";
import { api } from "../../api/client";
import { defaultThresholds, type ImpactRow, type PendingTransaction, type Profile, type TransactionOutcome } from "../../api/types";
import { RiskNotice, useTransactionRisk } from "./TransactionRisk";
import { hasUnderestimate } from "./ImpactComparison";
import { ReviewDialog } from "./ReviewSql";

export type HeldBatch = PendingTransaction & { sql: string; draft?: boolean };

export function TransactionReview({profile, batch, impact, onInspect, onEnd}: {
  impact?: ImpactRow[]; onInspect: (pid: number) => void;
  profile: Profile; batch: HeldBatch; onEnd: (result: TransactionOutcome | null, error?: string) => void;
}) {
  const { id } = profile;
  const { token, sql, affected, overLimit } = batch;
  const [seconds, setSeconds] = useState(Math.ceil(batch.remainingMs / 1000));
  const [confirm, setConfirm] = useState(false);
  const [acknowledged, setAcknowledged] = useState(false);
  const needsAck = overLimit && (!acknowledged || affected == null);
  const count = affected == null ? "Row count unavailable" :
    affected.toLocaleString() + (affected === 1 ? " row affected" : " rows affected") +
    (batch.partial ? " · Additional changes not counted" : "");
  const [finishing, setFinishing] = useState("");
  const risk = useTransactionRisk(id, token, !finishing && seconds > 0);
  const [error, setError] = useState("");
  const deadline = useRef(Date.now() + batch.remainingMs);
  const finishingNow = useRef(false);
  const statusRequest = useRef<symbol | null>(null);
  const commitError = useRef("");

  // The database session lives in Rust. Sleeping or throttling the renderer
  // must not reset the timeout or let a late status reply override a commit.
  async function sync() {
    if (finishingNow.current || statusRequest.current) return;
    const request = Symbol();
    statusRequest.current = request;
    try {
      const remaining = await api.transactionStatus(id, token);
      if (request !== statusRequest.current) return;
      if (remaining <= 0) {
        onEnd(commitError.current ? null : "expired", commitError.current);
        return;
      }
      deadline.current = Date.now() + remaining;
      setSeconds(Math.ceil(remaining / 1000));
      setError(commitError.current);
    } catch (err) {
      if (request === statusRequest.current) setError("Unable to verify transaction state. " + String(err));
    } finally {
      if (request === statusRequest.current) statusRequest.current = null;
    }
  }

  useEffect(() => {
    let ticks = 0;
    const tick = () => {
      const left = Math.max(0, Math.ceil((deadline.current - Date.now()) / 1000));
      setSeconds(left);
      // A stricter server timeout can close the session before the countdown.
      // This checks Rust's local state without keeping PostgreSQL awake.
      if (!left || ++ticks % 5 === 0) void sync();
    };
    const timer = window.setInterval(tick, 1000);
    const focus = () => { void sync(); };
    const leave = () => {
      if (!finishingNow.current) void api.finishTransaction(id, token, false).catch(() => {});
    };
    window.addEventListener("focus", focus);
    window.addEventListener("pagehide", leave);
    return () => {
      statusRequest.current = null;
      window.clearInterval(timer);
      window.removeEventListener("focus", focus);
      window.removeEventListener("pagehide", leave);
    };
  }, [id, token]);

  async function finish(commit: boolean) {
    if (finishingNow.current || (commit && needsAck)) return;
    if (commit && (Date.now() >= deadline.current || error || commitError.current)) {
      setConfirm(false);
      void sync();
      return;
    }
    finishingNow.current = true;
    statusRequest.current = null;
    setConfirm(false);
    setFinishing(commit ? "Committing…" : "Rolling back…");
    try {
      const outcome = commit && overLimit && affected != null
        ? await api.finishTransaction(id, token, true, affected)
        : await api.finishTransaction(id, token, commit);
      if (outcome === "expired" && commitError.current) onEnd(null, commitError.current);
      else onEnd(outcome);
    } catch (err) {
      const message = String(err) || "No confirmation received.";
      if (commit) commitError.current = message;
      setError(message);
      finishingNow.current = false;
      setFinishing("");
      void sync();
    }
  }

  const clock = Math.floor(seconds / 60) + ":" + String(seconds % 60).padStart(2, "0");
  return <>
    <header className="transaction-bar">
      <strong>Uncommitted</strong>
      <span><Clock3 size={14}/>{finishing || (seconds ? "Auto-rollback in " + clock : "Checking transaction…")}</span>
      <div className="spacer"/>
      <button className="primary" onClick={() => finish(false)} disabled={!!finishing}><Undo2 size={14}/>Roll back</button>
      <button className="commit" onClick={() => { setAcknowledged(false); setConfirm(true); }}
        disabled={!!finishing || !seconds || !!error}>Commit…</button>
    </header>
    {affected !== undefined && <div className={"batch-impact" + (overLimit ? " over-limit" : "")}>
      <strong>{batch.draft ? "Draft Diff" : "Batch"} · {count}</strong>
      {overLimit && " · Above the transaction threshold of " + (profile.thresholds ?? defaultThresholds).transaction.toLocaleString() + " rows."}
    </div>}
    {!finishing && <RiskNotice sample={risk} onInspect={onInspect}/>}
    {error && <div role="alert" className="transaction-error">{error} Check the database before retrying.</div>}
    <pre className="transaction-sql" aria-label="Executed SQL">{sql}</pre>
    {confirm && <ReviewDialog title="Commit this transaction?" profile={profile} close={() => setConfirm(false)}>
      <p>{affected !== undefined && <strong>{count}. </strong>}Committing makes this batch permanent.</p>
      <RiskNotice sample={risk}/>
      {impact && hasUnderestimate(impact) && <p className="impact-notices" role="alert">
        Actual impact significantly exceeds the estimate. Check the affected rows before committing.
      </p>}
      <pre>{sql}</pre>
      {overLimit && <label className="limit-ack">
        <input type="checkbox" checked={acknowledged} onChange={e => setAcknowledged(e.target.checked)}/>
        I verified the {batch.partial ? "reported count" : "total"} of {affected?.toLocaleString()} affected {affected === 1 ? "row" : "rows"}.
      </label>}
      <footer>
        <span>Auto-rollback in {clock}</span>
        <button autoFocus onClick={() => setConfirm(false)}>Back to results</button>
        <button className="danger" onClick={() => finish(true)} disabled={!seconds || !!error || needsAck}>Confirm commit</button>
      </footer>
    </ReviewDialog>}
  </>;
}
