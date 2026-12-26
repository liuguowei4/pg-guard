import { useEffect, useState } from "react";
import { RefreshCw, Search, X } from "lucide-react";
import { api } from "../../api/client";
import type { DbObject, Profile } from "../../api/types";
import { SchemaTree } from "./SchemaTree";

interface Props {
  profile: Profile;
  objects: DbObject[];
  setObjects: (objects: DbObject[]) => void;
  selected: DbObject | null;
  onOpen: (object: DbObject) => void;
  disabled: boolean;
}

export function Explorer({profile, objects, setObjects, selected, onOpen, disabled}: Props) {
  const [filter, setFilter] = useState("");
  const [refresh, setRefresh] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  useEffect(() => {
    let current = true;
    setLoading(true);
    setObjects([]);
    setError("");
    const load = window.setTimeout(() => {
      api.objects(profile.id).then(data => { if (current) setObjects(data); })
        .catch(e => { if (current) setError(String(e)); })
        .finally(() => { if (current) setLoading(false); });
    }, 0);
    return () => { current = false; clearTimeout(load); };
  }, [profile, refresh, setObjects]);

  return <>
    <div className="section-label">Explorer
      <button title="Refresh objects" aria-label="Refresh objects" disabled={loading} onClick={() => setRefresh(n => n+1)}>
        <RefreshCw size={14} className={loading ? "spin" : ""}/>
      </button>
    </div>
    <label className="filter">
      <Search size={14}/>
      <input placeholder="Filter objects…" aria-label="Filter objects" spellCheck={false} value={filter} onChange={e => setFilter(e.target.value)}/>
      {filter && <button title="Clear filter" onClick={() => setFilter("")}><X size={13}/></button>}
    </label>
    {error ? <div className="tree-status" role="alert">{error}</div> :
      loading ? <div className="tree-status">Loading objects…</div> :
      <SchemaTree key={profile.id} profileId={profile.id} filter={filter} objects={objects}
        selected={selected} onOpen={onOpen} disabled={disabled}/>}
  </>;
}
