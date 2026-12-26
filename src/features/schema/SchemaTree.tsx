import { useMemo, useState } from "react";
import { ChevronRight, Database, Eye, Folder, FolderOpen, ListTree, Table2, TableProperties } from "lucide-react";
import type { DbObject } from "../../api/types";
import { RelationBranches, useStructure } from "./Structure";
import { RelationDialog } from "./RelationDialog";
import "./schema.css";

interface Props {
  profileId: string;
  objects: DbObject[];
  filter: string;
  onOpen: (object: DbObject) => void;
  selected: DbObject | null;
  disabled: boolean;
}

const groups = [
  { kind: "table", label: "Tables", Icon: Table2 },
  { kind: "view", label: "Views", Icon: Eye },
  { kind: "index", label: "Indexes", Icon: ListTree },
] as const;

function groupObjects(objects: DbObject[], query: string) {
  const schemas = new Map<string, Record<DbObject["kind"], DbObject[]>>();
  for (const object of objects) {
    const { schema, name, kind, parent } = object;
    if (query && !`${schema}.${name}`.toLowerCase().includes(query)
        && !parent?.toLowerCase().includes(query)) continue;
    if (!schemas.has(schema)) schemas.set(schema, { table: [], view: [], index: [] });
    schemas.get(schema)![kind].push(object);
  }
  return schemas;
}

export function SchemaTree({ profileId, objects, filter, onOpen, selected, disabled }: Props) {
  const query = filter.trim().toLowerCase();
  const schemas = useMemo(() => groupObjects(objects, query), [objects, query]);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [search, setSearch] = useState({ query: "", expanded: {} as Record<string, boolean> });
  const structure = useStructure(profileId);

  // Keep search disclosures separate so clearing the filter restores the original tree.
  function branch(key: string, initiallyOpen: boolean) {
    const state = query ? (search.query === query ? search.expanded : {}) : expanded;
    const open = state[key] ?? (Boolean(query) || initiallyOpen);
    function toggle() {
      const next = { ...state, [key]: !open };
      if (query) setSearch({ query, expanded: next });
      else setExpanded(next);
    }
    return { open, toggle };
  }

  return (
    <><nav className="pg-schema" aria-label="Database objects">
      {!schemas.size && (
        <p role="status">{query ? "No matching objects" : "No objects to display"}</p>
      )}
      {Array.from(schemas, ([schema, entries], i) => {
        const root = branch(`schema:${schema}`, schema === "public" || (!schemas.has("public") && i === 0));
        return (
          <div key={schema}>
            <button type="button" className="pg-schema-root" title={schema}
              aria-expanded={root.open} onClick={root.toggle}>
              <ChevronRight size={14} /><Database size={15} /><span>{schema}</span>
            </button>
            {root.open && groups.map(({ kind, label, Icon }) => {
              const items = entries[kind];
              if (query && !items.length) return null;
              const group = branch(`${kind}:${schema}`, kind === "table");
              const open = group.open && items.length > 0;
              const FolderIcon = open ? FolderOpen : Folder;
              return (
                <div key={kind} className="pg-schema-group">
                  <button type="button" disabled={!items.length} aria-expanded={open} onClick={group.toggle}>
                    <ChevronRight size={14} /><FolderIcon size={15} /><span>{label}</span>
                    <small>{items.length}</small>
                  </button>
                  {open && items.map(object => {
                    const active = selected?.schema === schema && selected.kind === kind && selected.name === object.name;
                    const title = `${schema}.${object.name}${object.parent ? ` on ${object.parent}` : ""}`;
                    const browse = (
                      <button type="button" className="pg-schema-item" key={object.name} title={title}
                        aria-current={active || undefined} disabled={disabled} onClick={() => onOpen(object)}>
                        <Icon size={14} /><span>{object.name}</span>
                      </button>
                    );
                    if (kind === "index") return browse;
                    const node = structure.node(object);
                    return <div key={object.name}>
                      <div className="relation-row">
                        <button className="relation-toggle" aria-expanded={node.expanded}
                          aria-label={(node.expanded ? "Collapse" : "Expand") + " structure of " + title} onClick={node.toggle}>
                          <ChevronRight size={14}/>
                        </button>
                        {browse}
                        <button className="structure-button" aria-haspopup="dialog"
                          title={"View structure of " + title} aria-label={"View structure of " + title}
                          onClick={() => node.inspect("columns")}><TableProperties size={15}/></button>
                      </div>
                      {node.expanded && <RelationBranches state={node.state} reload={node.reload} inspect={node.inspect}/>}
                    </div>;
                  })}
                </div>
              );
            })}
          </div>
        );
      })}
    </nav>
    {structure.dialog && <RelationDialog {...structure.dialog}/>}</>
  );
}
