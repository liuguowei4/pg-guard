import { useEffect, useMemo, useState } from "react";
import { Database, Info, LockKeyhole, Pencil, Plus } from "lucide-react";
import { api, desktop } from "./api/client";
import type { DbObject, Profile } from "./api/types";
import { Explorer } from "./features/schema/Explorer";
import { createMetadata, MetadataContext } from "./features/schema/metadata";
import { Workbench } from "./features/workbench/Workbench";
import { Welcome } from "./features/workbench/Welcome";
import { ConnectionDialog } from "./features/connections/ConnectionDialog";
import { AboutDialog } from "./features/about/AboutDialog";
import mark from "../src-tauri/mark.svg";

export default function App() {
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [active, setActive] = useState<Profile | null>(null);
  const [editing, setEditing] = useState<Profile | null | undefined>();
  const [aboutOpen, setAboutOpen] = useState(false);
  const [error, setError] = useState("");
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const [transactionOpen, setTransactionOpen] = useState(false);
  const [selected, setSelected] = useState<DbObject | null>(null);
  const [objects, setObjects] = useState<DbObject[]>([]);
  // Refreshing Explorer or opening a profile replaces the cache. Late reads
  // can only populate the old instance, never the current connection.
  const metadata = useMemo(() => active && createMetadata(active.id), [active, objects]);
  const [revision, setRevision] = useState(0);
  const [buffers, setBuffers] = useState<Record<string,string>>({});
  useEffect(() => { api.list().then(setProfiles).catch(err => setError(String(err))); }, []);

  function open(profile: Profile | null) {
    setSelected(null);
    setObjects([]);
    setActive(profile);
    setRevision(n => n + 1);
  }

  async function save(p: Profile, password: string | null) {
    const saved = await api.save(p, password);
    setProfiles(await api.list());
    if (editing && (editing.host !== p.host || editing.user !== p.user || editing.database !== p.database
      || editing.port !== p.port || editing.environment !== p.environment || editing.tls !== p.tls)) {
      setBuffers(current => ({...current, [p.id]: ""}));
    }
    open(saved);
  }
  async function remove(id: string) {
    await api.delete(id);
    setProfiles(current => current.filter(p => p.id !== id));
    setBuffers(current => { const copy = {...current}; delete copy[id]; return copy; });
    if (active?.id === id) open(null);
  }
  const locked = busy || dirty || transactionOpen;
  return <MetadataContext value={metadata}><div className="shell">
    <aside className="sidebar">
      <div className="brand">
        <img src={mark} width="29" height="29" alt="" />PG Guard
        <button aria-haspopup="dialog" disabled={busy || transactionOpen} onClick={() => setAboutOpen(true)}>
          <Info size={15}/>About
        </button>
      </div>
      <div className="section-label">Connections <button disabled={locked} aria-label="New connection" title="New connection" onClick={() => setEditing(null)}><Plus size={17}/></button></div>
      <div className="profiles">
        {profiles.map((p, i) => <div key={p.id}>
          {p.group && p.group !== profiles[i-1]?.group && <div className="group">{p.group}</div>}
          <div className={active?.id === p.id ? "profile current" : "profile"}>
            <button className="profile-select" disabled={locked} onClick={() => { if (p.id !== active?.id) open(p); }} title={p.user+"@"+p.host+":"+p.port+"/"+p.database}>
              <Database size={15}/><span>{p.name}</span><small className={p.environment}>{p.environment}</small>
            </button>
            <button disabled={locked} aria-label={"Edit "+p.name} title="Edit connection" onClick={() => setEditing(p)}><Pencil size={13}/></button>
          </div>
        </div>)}
        {!profiles.length && <div className="empty-profiles">No saved connections</div>}
      </div>
      {active && <Explorer key={revision} profile={active} selected={selected}
        objects={objects} setObjects={setObjects}
        disabled={locked} onOpen={item => setSelected({...item})}/>}
      <div className="sidebar-foot"><LockKeyhole size={13}/>Local storage · No telemetry</div>
    </aside>
    <main className="workspace">
      {!active ? <Welcome saved={profiles.length > 0} error={error} desktop={desktop} add={() => setEditing(null)}/>
        : <Workbench key={revision} profile={active} objects={objects} object={selected} clearObject={() => setSelected(null)}
        sql={buffers[active.id] ?? "SELECT current_database(), current_user, version();"}
        setSql={value => setBuffers(prev => ({...prev, [active.id]: value}))}
        busy={busy} setBusy={setBusy} dirty={dirty} setDirty={setDirty} setTransactionOpen={setTransactionOpen}
        edit={() => setEditing(active)} />}
    </main>
    {aboutOpen && <AboutDialog onClose={() => setAboutOpen(false)}/>}
    {editing !== undefined && <ConnectionDialog initial={editing} onClose={() => setEditing(undefined)} onSave={save} onDelete={remove} onTest={api.test}/>}
  </div></MetadataContext>;
}
