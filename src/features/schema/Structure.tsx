import { useState } from "react";
import { ChevronRight, Columns3, KeyRound, ListTree, LoaderCircle, ShieldCheck } from "lucide-react";
import type { DbObject } from "../../api/types";
import { relationKey, useMetadata, type LoadState } from "./metadata";

export const sections = [
  { id: "columns", title: "Columns", Icon: Columns3 },
  { id: "indexes", title: "Indexes", Icon: ListTree },
  { id: "constraints", title: "Constraints", Icon: ShieldCheck },
] as const;
export type Section = typeof sections[number]["id"];
type Inspect = (section: Section, name?: string) => void;
interface Inspection { object: DbObject; section: Section; name?: string }
export interface StructureProps { state: LoadState; reload: () => void }
export interface DialogProps extends StructureProps, Inspection { close: () => void }

export function useStructure(profileId: string) {
  const metadata = useMetadata(profileId);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [current, setCurrent] = useState<Inspection | null>(null);

  function node(object: DbObject) {
    const key = relationKey(object);
    const state = metadata.read(object) ?? "loading";
    const open = !!expanded[key];
    const reload = () => metadata.load(object, true);
    function toggle() {
      if (!open) metadata.load(object);
      setExpanded(prev => ({ ...prev, [key]: !open }));
    }
    function inspect(section: Section, name?: string) {
      metadata.load(object);
      setCurrent({ object, section, name });
    }
    return { state, expanded: open, toggle, inspect, reload };
  }
  const dialog = current && { ...current, ...node(current.object), close: () => setCurrent(null) };
  return { node, dialog };
}

export function StructureStatus({ state, reload }: StructureProps) {
  if (state === "loading") return <div role="status" className="structure-message">
    <LoaderCircle className="spin" size={14}/> Loading structure…
  </div>;
  if ("error" in state) return <div role="alert" className="structure-message">
    {state.error}<button onClick={reload}>Retry</button>
  </div>;
  return null;
}

export function RelationBranches({ state, reload, inspect }: StructureProps & { inspect: Inspect }) {
  const [expanded, setExpanded] = useState({ columns: true, indexes: false, constraints: false });
  if (state === "loading" || "error" in state) return <StructureStatus state={state} reload={reload}/>;
  const { data } = state;
  return <div className="relation-branches">
    {sections.map(({ id, title, Icon }) => {
      const items = data[id];
      const open = expanded[id] && items.length > 0;
      return <div key={id}>
        <button className="structure-group" onClick={() => setExpanded({ ...expanded, [id]: !open })}
          aria-expanded={open} disabled={!items.length}>
          <ChevronRight size={13}/><Icon size={13}/>{title}<small>{items.length}</small>
        </button>
        {open && items.map(item => {
          const pk = id === "columns" && data.primaryKey.includes(item.name);
          const hint = "dataType" in item ? item.dataType : "method" in item ? item.method : item.kind;
          const description = "definition" in item ? item.definition :
            [item.dataType, pk && "PRIMARY KEY", item.notNull && "NOT NULL", item.comment].filter(Boolean).join(" · ");
          return <button key={item.name} className="structure-item" aria-haspopup="dialog"
            title={item.name + " · " + description} onClick={() => inspect(id, item.name)}>
            {pk && <KeyRound aria-label="Primary key" size={13}/>}
            <span>{item.name}</span><small>{hint}</small>
          </button>;
        })}
      </div>;
    })}
  </div>;
}
