import { useEffect, useState } from "react";
import { ArrowUpRight, CheckCircle2, CircleX, Trash2 } from "lucide-react";
import { api } from "../../api/client";
import type { HistoryEntry } from "../../api/types";

export function History({ id, load, record, setRecord }: {
  id: string; load: (sql:string) => void; record:boolean; setRecord:(value:boolean) => void;
}) {
  const [rows, setRows] = useState<HistoryEntry[]>([]);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState(false);
  useEffect(() => {
    let current = true;
    api.history(id).then(data => { if (current) setRows(data); }).catch(e => setError(String(e)));
    return () => { current = false; };
  }, [id]);
  async function clear() {
    if (!confirm) { setConfirm(true); return; }
    try { await api.clear(id); setRows([]); setConfirm(false); }
    catch (err) { setError(String(err)); }
  }
  return <section className="history">
    <header><label><input type="checkbox" checked={record} onChange={e => setRecord(e.target.checked)} />Save SQL locally for this session</label>
      <span>SQL editor and Draft Diff · Up to 100 entries · SQL may include sensitive values</span>
      {confirm && <button onClick={() => setConfirm(false)}>Cancel</button>}
      <button disabled={!rows.length} onClick={clear}><Trash2 size={13}/>{confirm ? "Confirm clear" : "Clear"}</button>
    </header>
    {error && <p role="alert">{error}</p>}
    {!rows.length && !error && <div className="result-hint">No saved queries for this connection</div>}
    {rows.map(row => <button key={row.id} title="Load SQL into editor without running it" onClick={() => load(row.sql)}>
      {row.success ? <CheckCircle2 size={15} color="#168466" aria-label="Succeeded"/> : <CircleX size={15} color="#c42f41" aria-label="Failed"/>}
      <span className="history-source" data-source={row.source}>{row.source === "draftDiff" ? "Draft Diff" : "SQL editor"}</span>
      <code>{row.sql}</code><span>{row.durationMs} ms</span><time>{new Date(row.timestamp).toLocaleString()}</time><ArrowUpRight size={14}/>
    </button>)}
  </section>;
}
