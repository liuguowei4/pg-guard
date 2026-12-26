import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Check, Copy, Eye, KeyRound, RefreshCw, Search, Table2, X } from "lucide-react";
import type { ColumnInfo, ConstraintInfo, IndexInfo, RelationDetails } from "../../api/types";
import { sections, StructureStatus, type DialogProps, type Section } from "./Structure";
import "./structure.css";

const quote = (identifier: string) => '"' + identifier.replaceAll('"', '""') + '"';

function CopyButton({ text, label }: { text: string; label: string }) {
  const [status, setStatus] = useState("");
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setStatus("Copied");
    } catch {
      setStatus("Copy failed");
    }
  }
  return <button className="structure-copy" aria-label={status || label} title={status || label}
    onClick={copy} onBlur={() => setStatus("")}>
    {status === "Copied" ? <Check size={14}/> : <Copy size={14}/>}
    {status === "Copy failed" && <span role="alert">{status}</span>}
  </button>;
}

function expression(column: ColumnInfo) {
  if (column.identity) return "GENERATED " + column.identity + " AS IDENTITY";
  if (column.generated) return "GENERATED ALWAYS AS (" + column.defaultExpression + ")";
  return column.defaultExpression;
}

function ColumnRow({ column, primary }: { column: ColumnInfo; primary: boolean }) {
  const value = expression(column);
  return <>
    <th scope="row">
      {primary && <KeyRound size={13} aria-label="Primary key" className="key-icon"/>}
      <code>{column.name}</code>
      {column.comment && <div className="structure-comment">{column.comment}</div>}
    </th>
    <td><code className="structure-type">{column.dataType}</code></td>
    <td>{column.notNull ? "NOT NULL" : "Nullable"}</td>
    <td>{value ? <code>{value}</code> : "—"}</td>
    <td><CopyButton text={quote(column.name)} label={"Copy column name " + column.name}/></td>
  </>;
}

function DefinitionRow({ item }: { item: IndexInfo | ConstraintInfo }) {
  const index = "method" in item;
  return <>
    <th scope="row"><code>{item.name}</code></th>
    <td>
      {index ? <>
        <strong>{item.method}</strong>
        {item.primary ? <small>PRIMARY</small> : item.unique && <small>UNIQUE</small>}
        {!item.valid && <small className="invalid">INVALID</small>}
      </> : <>
        <strong>{item.kind}</strong>
        {!item.validated && <small className="invalid">NOT VALID</small>}
      </>}
    </td>
    <td><code>{item.definition}</code></td>
    <td><CopyButton text={item.definition} label={"Copy definition of " + item.name}/></td>
  </>;
}

function StructureTable({ data, section, focus, filter }: {
  data: RelationDetails; section: Section; focus?: string; filter: string;
}) {
  const target = useRef<HTMLTableRowElement>(null);
  const query = filter.trim().toLowerCase();
  const items = data[section].filter(item => {
    if (!query) return true;
    const parts = "dataType" in item
      ? [item.dataType, item.comment, expression(item), item.notNull ? "not null" : "nullable",
        data.primaryKey.includes(item.name) && "primary key"]
      : [item.definition, "kind" in item ? item.kind : item.method];
    return [item.name, ...parts].filter(Boolean).join(" ").toLowerCase().includes(query);
  });
  useEffect(() => {
    target.current?.scrollIntoView?.({ block: "center" });
  }, [focus, section]);
  if (!items.length) return <p className="structure-empty" role="status">
    {data[section].length ? "No matching " + section : "No " + section}
  </p>;
  return <table aria-label={section}>
    <thead><tr>
      {section === "columns"
        ? <><th>Column</th><th>Data type</th><th>Nullability</th><th>Default / generation</th></>
        : <><th>Name</th><th>{section === "indexes" ? "Method" : "Type"}</th><th>Definition</th></>}
      <th aria-label="Copy"/>
    </tr></thead>
    <tbody>{items.map(item => <tr key={item.name} aria-current={item.name === focus || undefined}
      ref={item.name === focus ? target : null}>
      {"dataType" in item
        ? <ColumnRow column={item} primary={data.primaryKey.includes(item.name)}/>
        : <DefinitionRow item={item}/>}
    </tr>)}</tbody>
  </table>;
}

export function RelationDialog({ object, state, reload, close, section: initial, name }: DialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [section, setSection] = useState<Section>(initial);
  const [filter, setFilter] = useState("");
  const Icon = object.kind === "view" ? Eye : Table2;
  const qualified = quote(object.schema) + "." + quote(object.name);
  const data = state !== "loading" && "data" in state ? state.data : null;
  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);

  return <dialog ref={dialog} className="structure-dialog" aria-labelledby="structure-title" onCancel={close}>
    <header>
      <Icon size={19}/>
      <h2 id="structure-title">{object.schema}.{object.name}</h2>
      <CopyButton text={qualified} label="Copy qualified name"/>
      <div className="spacer"/>
      <button disabled={state === "loading"} onClick={reload} aria-label="Refresh structure" title="Refresh structure">
        <RefreshCw size={15} className={state === "loading" ? "spin" : ""}/>
      </button>
      <button aria-label="Close structure" onClick={close}><X size={17}/></button>
    </header>
    {data ? <>
      {data.comment && <p className="relation-comment">{data.comment}</p>}
      <div className="key-summary">
        <KeyRound size={14} className={data.primaryKey.length ? "key-icon" : ""}/>
        {data.primaryKey.length
          ? <>Primary key <code>{data.primaryKey.map(quote).join(", ")}</code></>
          : "No primary key"}
      </div>
      <div className="structure-controls">
        {sections.map(({id, title}) =>
          <button key={id} aria-pressed={section === id} onClick={() => {
            if (section !== id) { setSection(id); setFilter(""); }
          }}>{title}<span>{data[id].length}</span></button>)}
        <label className="filter">
          <Search size={14}/>
          <input type="search" aria-label={"Filter " + section} placeholder={"Filter " + section + "…"}
            value={filter} onChange={e => setFilter(e.target.value)} spellCheck={false}/>
        </label>
      </div>
      <div key={section} className="structure-body">
        <StructureTable data={data} section={section} focus={section === initial ? name : undefined} filter={filter}/>
      </div>
    </> : <StructureStatus state={state} reload={reload}/>}
  </dialog>;
}
