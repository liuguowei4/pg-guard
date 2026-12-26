import {
  useEffect, useId, useLayoutEffect, useMemo, useRef, useState,
  type KeyboardEvent, type ReactNode, type RefObject,
} from "react";
import type { DbObject } from "../../api/types";
import { KeyRound } from "lucide-react";
import { useMetadata } from "../schema/metadata";
import { catalogSuggestions, completeCatalog, completeColumns, completionSite, sqlTokens } from "./sqlLanguage";
import { columnSource } from "./columnSource";
import { baseTables, projectedColumns } from "./queryProjection";
import "./editor.css";

interface Props {
  value: string;
  onChange: (sql: string) => void;
  onRun: () => void;
  disabled: boolean;
  inputRef?: RefObject<HTMLTextAreaElement | null>;
  objects?: DbObject[];
  profileId?: string;
  onSelection?: (sql: string | null) => void;
}

export function selectedSql(el: HTMLTextAreaElement | null) {
  if (!el || el.selectionStart === el.selectionEnd) return null;
  return el.value.slice(el.selectionStart, el.selectionEnd);
}

// The native textarea is the only source of executable text.
function highlight(text: string, tokens: ReturnType<typeof sqlTokens>) {
  if (!tokens) return null;
  const parts: ReactNode[] = [];
  let cursor = 0;
  for (const { start, end, kind } of tokens) {
    if (cursor < start) parts.push(text.slice(cursor, start));
    parts.push(<span key={start} className={"sql-" + kind}>{text.slice(start, end)}</span>);
    cursor = end;
  }
  parts.push(text.slice(cursor));
  return parts;
}

interface Request { cursor: number; explicit: boolean }

export function SqlEditor({ value, onChange, onRun, disabled, inputRef, objects, profileId, onSelection }: Props) {
  const local = useRef<HTMLTextAreaElement>(null);
  const input = inputRef ?? local;
  const color = useRef<HTMLPreElement>(null);
  const gutter = useRef<HTMLPreElement>(null);
  const marker = useRef<HTMLSpanElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const listId = useId();
  const [composing, setComposing] = useState(false);
  const [request, setRequest] = useState<Request | null>(null);
  const [active, setActive] = useState<number | null>(null);
  const text = value.replace(/\r\n?/g, "\n");
  const tokens = useMemo(() => sqlTokens(text), [text]);
  const parts = useMemo(() => highlight(text, tokens), [text, tokens]);
  const lines = (text.match(/\n/g)?.length ?? 0) + 1;
  const numbers = useMemo(() => Array.from({ length: lines }, (_, i) => i + 1).join("\n"), [lines]);
  const catalog = useMemo(() => catalogSuggestions(objects ?? []), [objects]);
  const metadata = useMetadata(profileId ?? "");
  const site = useMemo(() => request && !disabled && !composing && objects
    ? completionSite(text, request.cursor, tokens, request.explicit) : null,
    [text, tokens, request, disabled, composing, objects]);
  const source = useMemo(() => site && profileId && tokens && objects && (site.qualified || request?.explicit)
    ? columnSource(text, site, tokens, objects) : undefined,
    [text, site, tokens, objects, profileId, request]);
  const tables = useMemo(() => source ? baseTables(source) : [], [source]);
  useEffect(() => {
    for (const table of tables) {
      const state = metadata.read(table);
      const retry = !!request?.explicit && !!state && state !== "loading" && "error" in state;
      metadata.load(table, retry);
    }
  }, [tables, metadata, request]);
  // Read only the current target. Late results warm the cache but cannot
  // restore a dismissed menu or replace suggestions for another alias.
  const revision = metadata.revision();
  const { menu, hint } = useMemo(() => {
    if (!request || !site) return {};
    if (source) {
      const entries = tables.map(metadata.read);
      if (entries.some(e => !e || e === "loading")) return { hint: "Loading columns…" };
      const details = (table: DbObject) => {
        const entry = metadata.read(table);
        return entry && entry !== "loading" && "data" in entry ? entry.data : undefined;
      };
      const data = source.kind === "projection"
        ? { columns: projectedColumns(source, table => details(table)?.columns ?? []) }
        : details(source);
      const menu = data && completeColumns(site, data);
      if (menu) return { menu };
      if (entries.some(e => e && e !== "loading" && "error" in e))
        return { hint: "Columns unavailable. Press Ctrl + Space to retry." };
      if (site.qualified) return {};
    }
    return { menu: completeCatalog(site, catalog, request.explicit) };
  }, [catalog, request, site, source, tables, metadata, revision]);
  const sourceName = source?.kind === "projection" ? source.name : source && source.schema + "." + source.name;
  const index = menu && active !== null && active < menu.options.length ? active : 0;

  function syncScroll(scrolled = false) {
    const el = input.current!;
    const y = -el.scrollTop + "px";
    gutter.current!.style.transform = "translateY(" + y + ")";
    color.current!.style.transform = "translate(" + -el.scrollLeft + "px, " + y + ")";
    // Measure the caret with the same font and tab stops, including wide characters.
    const box = list.current;
    const point = marker.current;
    if (!box || !point) return;
    const x = point.offsetLeft - el.scrollLeft;
    const top = point.offsetTop - el.scrollTop;
    const left = Math.max(0, Math.min(x, el.clientWidth - box.offsetWidth));
    box.style.left = el.parentElement!.offsetLeft + left + "px";
    box.style.top = top + parseFloat(getComputedStyle(el).lineHeight) + "px";
    // A textarea can scroll the caret into view *after* React's layout pass.
    // Clamp the menu initially and allow one glyph of rounding at the edge.
    const margin = Math.max(1, point.offsetWidth);
    if (scrolled && (top < -margin || top > el.clientHeight + margin || x < -margin || x > el.clientWidth + margin))
      setRequest(null);
  }

  useLayoutEffect(() => syncScroll(), [text, composing, menu, hint]);
  useLayoutEffect(() => {
    if (!menu) return;
    const box = list.current!;
    const row = box.children[index] as HTMLElement;
    if (row.offsetTop < box.scrollTop) box.scrollTop = row.offsetTop;
    else if (row.offsetTop + row.offsetHeight > box.scrollTop + box.clientHeight) {
      box.scrollTop = row.offsetTop + row.offsetHeight - box.clientHeight;
    }
  }, [index, menu]);

  function suggest(el: HTMLTextAreaElement, explicit: boolean) {
    setActive(null);
    setRequest(objects && el.selectionStart === el.selectionEnd ? { cursor: el.selectionStart, explicit } : null);
  }

  function accept(i: number) {
    const el = input.current!;
    setRequest(null);
    if (!menu || disabled || el.selectionStart !== menu.cursor || el.selectionEnd !== menu.cursor) return;
    const option = menu.options[i];
    el.setRangeText(option.insert, menu.from, menu.cursor, "end");
    onChange(el.value);
    onSelection?.(null);
    if (option.kind === "schema") suggest(el, false);
  }

  function keyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (composing || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
    const shortcut = (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey;
    if (shortcut && event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      setRequest(null);
      if (!event.repeat && !disabled && text.trim()) onRun();
    } else if (shortcut && event.key === " " && objects && !disabled) {
      event.preventDefault();
      suggest(event.currentTarget, true);
    } else if (event.key === "Escape" && request) {
      setRequest(null);
      if (menu || source) event.preventDefault();
    } else if (menu && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) {
      // An ordinary newline must not silently qualify a table or change a keyword.
      if (event.key === "Tab" || (event.key === "Enter" && (request?.explicit || active !== null))) accept(index);
      else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        const count = menu.options.length;
        setActive((index + (event.key === "ArrowDown" ? 1 : -1) + count) % count);
      } else return;
      event.preventDefault();
    }
  }

  return <div className="sql-editor" data-plain={composing || !parts}>
    <div className="sql-gutter" aria-hidden="true"><pre ref={gutter}>{numbers}</pre></div>
    <div className="sql-source">
      <pre ref={color} aria-hidden="true">{parts}</pre>
      {site && (menu || hint) && <pre className="sql-measure" aria-hidden="true">{text.slice(0, site.cursor)}<span ref={marker}>|</span></pre>}
      <textarea ref={input} value={text} readOnly={disabled}
        aria-label="SQL editor" aria-keyshortcuts={objects ? "Control+Enter Meta+Enter Control+Space" : "Control+Enter Meta+Enter"}
        aria-autocomplete={objects ? "list" : undefined} aria-controls={menu ? listId : undefined}
        aria-activedescendant={menu ? listId + "-" + index : undefined}
        wrap="off" spellCheck={false} autoComplete="off" autoCorrect="off" autoCapitalize="off"
        onChange={event => {
          const el = event.currentTarget;
          onChange(el.value);
          onSelection?.(selectedSql(el));
          if (!composing) suggest(el, false);
        }}
        onSelect={event => {
          const el = event.currentTarget;
          onSelection?.(selectedSql(el));
          const { selectionStart, selectionEnd } = el;
          setRequest(prev => prev?.cursor === selectionStart && selectionStart === selectionEnd ? prev : null);
        }}
        onScroll={() => syncScroll(true)} onBlur={() => setRequest(null)} onPointerDown={() => setRequest(null)}
        onCompositionStart={() => { setComposing(true); setRequest(null); }} onCompositionEnd={() => setComposing(false)}
        onKeyDown={keyDown}/>
    </div>
    {hint && <div className="sql-options sql-hint" role="status" ref={list}>{hint}</div>}
    {menu && <div className="sql-options" ref={list} role="listbox" id={listId} aria-label="SQL suggestions">
      {menu.options.map(({ label, kind, schema, insert, dataType, primary }, i) =>
        <div key={i} role="option" aria-selected={i === index} id={listId + "-" + i}
          title={sourceName && kind === "column" ? [sourceName, insert, dataType].filter(Boolean).join(" · ") : insert}
          onMouseDown={e => e.preventDefault()} onClick={() => accept(i)}>
          <span>{primary && <KeyRound size={12} aria-label="Primary key"/>}{label}</span>
          <small>{dataType ?? (schema ? schema + " · " + kind : kind)}</small>
        </div>)}
    </div>}
  </div>;
}
