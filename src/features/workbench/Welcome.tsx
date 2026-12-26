import { useState } from "react";
import { CircleAlert, Plus, ShieldCheck } from "lucide-react";
import { api } from "../../api/client";
import type { Warning } from "../../api/types";
import { SqlEditor } from "./SqlEditor";

export function Welcome({saved, error, desktop, add}: {
  saved: boolean; error: string; desktop: boolean; add: () => void;
}) {
  const [sql, setSql] = useState("UPDATE public.orders\nSET status = 'archived';");
  const [warnings, setWarnings] = useState<Warning[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");

  async function check() {
    setBusy(true);
    setFailure("");
    setWarnings(null);
    try { setWarnings(await api.inspect(sql)); }
    catch (err) { setFailure(String(err)); }
    finally { setBusy(false); }
  }

  return <section className="welcome">
    <h1>{saved ? "Choose a connection" : "Connect to PostgreSQL"}</h1>
    <p>{saved ? "Select a saved connection to open the SQL workbench." :
      "Production starts in read-only mode. Preview grid edits as SQL before committing."}</p>
    <button className="primary" onClick={add}><Plus size={16}/>New connection</button>
    {error && <div role="alert">{error}</div>}
    {desktop ? <section className="sandbox" aria-label="Offline SQL check">
      <header><ShieldCheck size={17}/><strong>SQL guard</strong><span>Offline check</span></header>
      <SqlEditor value={sql} onChange={s => { setSql(s); setWarnings(null); setFailure(""); }}
        disabled={busy} onRun={check}/>
      {warnings?.map((w,i) => <div className="audit-line" key={i}>
        <CircleAlert size={15}/>Statement {w.statement} · {w.message}
      </div>)}
      {warnings?.length === 0 && <div className="audit-line clear"><ShieldCheck size={15}/>No guard rules triggered. Review the SQL before running it.</div>}
      {failure && <div className="audit-line" role="alert">{failure}</div>}
      <footer><span>Check the example or paste your own SQL. Nothing runs or gets saved.</span>
        <button onClick={check} disabled={busy || !sql.trim()}>Check SQL</button></footer>
    </section> : <p>Browser preview · Launch the desktop client with npm run tauri dev.</p>}
  </section>;
}
