import { useEffect, useRef, useState } from "react";
import {
  Check, ChevronRight, CircleAlert, Clock3, Database, History as HistoryIcon, LoaderCircle, LockKeyhole,
  Play, RefreshCw, ShieldCheck, ShieldOff, Square, Table2, Terminal, UnlockKeyhole,
} from "lucide-react";
import { api } from "../../api/client";
import type { DbObject, Edit, Profile, ResultItem, TransactionOutcome } from "../../api/types";
import { History } from "./History";
import { ReviewSql, type Review } from "./ReviewSql";
import { TransactionReview, type HeldBatch } from "./TransactionReview";
import { selectedSql, SqlEditor } from "./SqlEditor";
import { editorResults, resultCount, StatementResults, StatementStatus } from "./StatementResults";
import "./workbench.css";

interface Props {
  profile: Profile;
  objects: DbObject[];
  object: DbObject | null;
  clearObject: () => void;
  sql: string;
  setSql: (value:string) => void;
  busy: boolean;
  setBusy: (value:boolean) => void;
  dirty: boolean;
  setDirty: (value:boolean) => void;
  setTransactionOpen: (value:boolean) => void;
  edit: () => void;
}

interface Result {
  items: ResultItem[];
  active: number;
  failure?: string;
  rolledBack?: boolean;
  elapsed: number;
  key: number;
}

export function Workbench({profile, objects, object, clearObject, sql, setSql, busy, setBusy, dirty, setDirty, setTransactionOpen, edit}: Props) {
  const editor = useRef<HTMLTextAreaElement>(null);
  const [selection, setSelection] = useState<string | null>(null);
  const [result, setResult] = useState<Result | null>(null);
  const current = result?.items[result.active];
  const [review, setReview] = useState<Review | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [history, showHistory] = useState(false);
  const [record, setRecord] = useState(profile.environment !== "Prod");
  const [cancelling, setCancelling] = useState(false);
  const [committing, setCommitting] = useState(false);
  const [transaction, setTransaction] = useState(false);
  const [pending, setPending] = useState<HeldBatch | null>(null);
  const [transactionError, setTransactionError] = useState("");
  const draft = useRef<{token:string; edits:Edit[]} | null>(null);
  const locked = busy || dirty || !!pending;
  const {id, readOnly} = profile;
  const target = profile.user+"@"+profile.host+":"+profile.port+"/"+profile.database;
  const guarded = profile.guard || profile.environment === "Prod";

  async function execute(item: DbObject | null, confirmed?: Review, message = "") {
    if (pending || (locked && !message)) return;
    // Read the live range on either shortcut or click. Confirmation always
    // reuses the reviewed bytes, even if focus or the selection has moved.
    const liveSelection = selectedSql(editor.current);
    if (!item && !confirmed && selection !== null && liveSelection === null) {
      setSelection(null);
      return;
    }
    const batch = confirmed?.sql ?? liveSelection ?? sql;
    if (!item && !batch.trim()) return;
    if (!item) clearObject();
    setBusy(true);
    setReview(null);
    setError("");
    setTransactionError("");
    setNotice(message);
    showHistory(false);
    setResult(null);
    const start = performance.now();
    try {
      let output: Pick<Result, "items" | "active" | "failure" | "rolledBack">;
      if (item) {
        const grid = await api.browse(id, item, item.kind === "index");
        output = { items: [{ ...grid, command: null }], active: 0 };
      } else {
        const managed = confirmed?.transaction ?? transaction;
        const response = managed ? await api.run(id, batch, record, confirmed?.token, true)
          : await api.run(id, batch, record, confirmed?.token);
        if (response.status === "warning") {
          setReview({ ...response, sql: batch, transaction: managed });
          return;
        }
        output = editorResults(response);
        if (response.status === "complete" && response.transaction) {
          setPending({ ...response.transaction, sql: batch });
          setTransactionOpen(true);
        } else if (managed && response.status === "failed") {
          output.rolledBack = true;
        }
      }
      if (!output.items.length) {
        if (output.failure) setError((output.rolledBack ? "Transaction rolled back. " : "") + output.failure);
        else setNotice("No results returned");
        return;
      }
      setResult({ ...output, elapsed: Math.round(performance.now() - start), key: start });
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
      setCancelling(false);
    }
  }

  function transactionEnded(outcome: TransactionOutcome | null, reason?: string) {
    setPending(null);
    setTransactionOpen(false);
    if (outcome === null) {
      setTransactionError("Commit unconfirmed. Check the database before retrying. " + reason);
      return;
    }
    if (typeof outcome === "object") {
      setTransactionError("Commit rejected. Transaction rolled back. " + outcome.rejected);
      return;
    }
    setNotice(outcome === "committed" ? "Transaction committed" :
      outcome === "expired" ? "Transaction expired · Rolled back" : "Transaction rolled back");
  }

  // A fresh object reference represents an explicit click, including refreshes.
  useEffect(() => { if (object) void execute(object); }, [object]);

  async function cancel() {
    setCancelling(true);
    try { await api.cancel(); }
    catch (err) { setError(String(err)); setCancelling(false); }
  }

  async function preview(edits: Edit[]) {
    const meta = current && "editable" in current && current.editable;
    if (!meta || readOnly) throw new Error("This result is read-only.");
    const response = await api.preview(id, meta.table, meta.primaryKey, edits);
    draft.current = { token: response.token, edits };
    return response.sql;
  }

  async function apply(edits: Edit[]) {
    if (!draft.current || draft.current.edits !== edits || !object) throw new Error("Review these changes again.");
    const token = draft.current.token;
    draft.current = null;
    setCommitting(true);
    let count: number;
    try { count = await api.apply(id, token, record); }
    finally { setCommitting(false); }
    // A failed refresh must not make a successful commit appear to have failed.
    setDirty(false);
    await execute(object, undefined, count + (count === 1 ? " row committed" : " rows committed"));
  }

  return <>
    <header className={"target-bar " + profile.environment}>
      <Database size={16}/><strong title={profile.name}>{profile.name}</strong>
      <small className={profile.environment}>{profile.environment}</small>
      <ChevronRight size={14}/><span className="address" title={target}>{target}</span>
      <button disabled={locked} onClick={edit} title="Edit connection and guard settings">
        {guarded ? <ShieldCheck size={15} color="#108260"/> : <ShieldOff size={15}/>}
        {guarded ? "SQL guard" : "Guard off"}
      </button>
      <button disabled={locked} onClick={edit} className={readOnly ? "readonly" : "writable"} title="Edit read-only mode">
        {readOnly ? <LockKeyhole size={14}/> : <UnlockKeyhole size={14}/>}
        {readOnly ? "Read-only" : "Writes enabled"}
      </button>
    </header>
    <section className="editor-section">
      {pending ? <TransactionReview key={pending.token} profile={profile} batch={pending} onEnd={transactionEnded}/> :
      <header className="toolbar">
        <span><Terminal size={16}/>SQL editor</span>
        <div className="spacer"/>
        {dirty && <em>Review or discard drafts to continue</em>}
        {!busy && !dirty && <span className="editor-shortcuts">Complete <kbd>Ctrl + Space</kbd></span>}
        {!busy && !dirty && <label className="transaction-mode"
          title={readOnly ? "This connection is read-only." : "After execution, review results for up to two minutes while locks may still be held. Rollback cannot undo sequence advances or external effects."}>
          <input type="checkbox" checked={transaction} disabled={readOnly}
            onChange={event => setTransaction(event.target.checked)}/>
          Run in transaction
        </label>}
        {!busy && <kbd>Ctrl + Enter</kbd>}
        {busy ? <button onClick={cancel} disabled={cancelling} className="stop">
          <Square size={12} fill="currentColor"/>{cancelling ? "Cancelling…" : "Cancel"}
        </button> : <button className="primary" onClick={() => execute(null)} disabled={dirty || !(selection ?? sql).trim()}>
          <Play size={13} fill="currentColor"/>{selection === null ? "Run SQL" : "Run selection"}
        </button>}
      </header>}
      <div className="editor-region" hidden={!!pending}>
        <SqlEditor inputRef={editor} value={sql} objects={objects} profileId={id} onSelection={setSelection}
          onChange={setSql} onRun={() => void execute(null)} disabled={busy || !!review || !!pending}/>
      </div>
    </section>
    <header className="result-tabs">
      <button aria-pressed={!history} onClick={() => showHistory(false)}><Table2 size={15}/>
        {object ? object.schema+"."+object.name : "Results"}
        {result && result.items.length > 1 && <span className="result-count">{result.items.length}</span>}</button>
      <button aria-pressed={history} disabled={locked} onClick={() => showHistory(true)}><HistoryIcon size={15}/>History</button>
      <div className="spacer"/>
      {notice && <span className="notice" role="status"><Check size={14}/>{notice}</span>}
      {object && <button aria-label="Reload object" title="Reload object" disabled={locked} onClick={() => execute(object)}><RefreshCw size={14}/></button>}
    </header>
    {transactionError && <div role="alert" className="transaction-error">{transactionError}</div>}
    <div className="result-panel">
      {history ? <History id={id} load={value => {
        editor.current?.setSelectionRange(0, 0);
        setSelection(null);
        setSql(value);
        showHistory(false);
      }} record={record} setRecord={setRecord}/> :
        error ? <div role="alert" className="query-error"><CircleAlert size={17}/><pre>{error}</pre></div> :
        busy ? <div className="result-hint"><LoaderCircle size={21} className="spin"/>Running query…</div> :
        result ? <StatementResults key={result.key} results={result.items} active={result.active}
          select={active => setResult({ ...result, active })} failure={result.failure}
          readOnly={readOnly || !!pending} rolledBack={result.rolledBack}
          onDirtyChange={setDirty} onPreview={preview} onApply={apply}/> :
        <div className="result-hint"><Table2 size={27} strokeWidth={1.5}/>Run SQL or open a table from the explorer</div>}
    </div>
    <footer className="work-status">
      {result && current && !history && <>
        {result.items.length > 1 && <span>Statement {result.active + 1} of {result.items.length}</span>}
        {"status" in current ? <StatementStatus status={current.status}/> : <>
          <span>{resultCount(current)}</span>
          {current.truncated && <strong>Display limit reached</strong>}
        </>}
        <span><Clock3 size={12}/>{result.elapsed} ms{(result.items.length > 1 || result.failure) && " total"}</span></>}
      {committing && <span>Committing…</span>}
      <div className="spacer"/>
      <span>{record ? "Local history on" : "History off"}</span>
      <span>{profile.tls ? "TLS required" : "TLS off"}</span>
      <span>PostgreSQL</span>
    </footer>
    {review && <ReviewSql profile={profile} review={review} close={() => setReview(null)}
      confirm={managed => execute(null, { ...review, transaction: managed })}/>}
  </>;
}
