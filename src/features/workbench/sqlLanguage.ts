import type { DbObject } from "../../api/types";

const keywords = new Set((
  "ALL ALTER ANALYZE AND ANY ARRAY AS ASC BEGIN BETWEEN BY CASE CAST CHECK COLLATE COLUMN " +
  "COMMIT CONFLICT CONSTRAINT CREATE CROSS DATABASE DEFAULT DELETE DESC DISTINCT DO DROP ELSE " +
  "END EXCEPT EXISTS EXPLAIN FALSE FETCH FILTER FIRST FOR FOREIGN FROM FULL GRANT GROUP HAVING " +
  "IF IN INDEX INNER INSERT INTERSECT INTO IS JOIN KEY LAST LATERAL LEFT LIKE ILIKE LIMIT NOT " +
  "NULL NULLS OFFSET ON ONLY OR ORDER OUTER OVER PARTITION PRIMARY RECURSIVE REFERENCES " +
  "RETURNING REVOKE RIGHT ROLLBACK ROWS SCHEMA SELECT SET SHOW TABLE THEN TO TRANSACTION " +
  "TRUE TRUNCATE UNION UNIQUE UPDATE USING VALUES VIEW WHEN WHERE WINDOW WITH"
).split(" "));

const functions = new Set((
  "ABS ARRAY_AGG AVG COALESCE CONCAT COUNT CURRENT_DATABASE CURRENT_SCHEMA DATE_TRUNC EXTRACT " +
  "GENERATE_SERIES GREATEST JSON_AGG JSON_BUILD_OBJECT JSONB_AGG JSONB_BUILD_OBJECT JSONB_SET " +
  "LAG LEAD LEAST LENGTH LOWER MAX MIN NOW NULLIF PG_TYPEOF RANK ROUND ROW_NUMBER STRING_AGG " +
  "SUM TO_CHAR TO_JSONB UNNEST UPPER VERSION"
).split(" "));

const types = new Set((
  "BIGINT BIGSERIAL BOOLEAN BYTEA CHAR DATE DECIMAL DOUBLE FLOAT INT INTEGER INTERVAL " +
  "JSON JSONB NUMERIC REAL SERIAL SMALLINT TEXT TIME TIMESTAMP TIMESTAMPTZ UUID VARCHAR"
).split(" "));

function commentEnd(text: string, i: number) {
  let depth = 1;
  while (i < text.length && depth) {
    if (text.startsWith("/*", i)) { depth++; i += 2; }
    else if (text.startsWith("*/", i)) { depth--; i += 2; }
    else i++;
  }
  return depth ? text.length + 1 : i;
}

function quoteEnd(text: string, i: number, start: string) {
  const quote = start.at(-1);
  while (i < text.length) {
    const ch = text[i++];
    if (ch === quote) {
      if (text[i] !== quote) return i;
      i++;
    } else if (start.length === 2 && ch === "\\" && i < text.length) i++;
  }
  return text.length + 1;
}

type WordKind = "keyword" | "function" | "type";
export interface Token {
  start: number;
  end: number;
  kind: WordKind | "identifier" | "number" | "comment" | "string";
}

// Used only for rendering and suggestions. An unfinished quote or comment
// extends one position past EOF so that it covers the insertion point too.
export function sqlTokens(text: string): Token[] | null {
  if (text.length > 200_000) return null;
  const tokens = /--|\/\*|[eE]?'|"|\$(?:[a-zA-Z_\u0080-\uffff][\w\u0080-\uffff]*)?\$|\$?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|[a-zA-Z_\u0080-\uffff][\w$\u0080-\uffff]*/g;
  const parts: Token[] = [];
  let match;
  while ((match = tokens.exec(text))) {
    const token = match[0];
    let end = tokens.lastIndex;
    let kind: Token["kind"];
    if (token === "--") {
      const newline = text.indexOf("\n", end);
      end = newline < 0 ? text.length + 1 : newline + 1;
      kind = "comment";
    } else if (token === "/*") {
      end = commentEnd(text, end);
      kind = "comment";
    } else if (token.endsWith("'") || token === '"') {
      end = quoteEnd(text, end, token);
      kind = token === '"' ? "identifier" : "string";
    } else if (token.startsWith("$") && token.endsWith("$")) {
      const close = text.indexOf(token, end);
      end = close < 0 ? text.length + 1 : close + token.length;
      kind = "string";
    } else if (/^[\d$]/.test(token)) kind = "number";
    else {
      const word = token.toUpperCase();
      if (keywords.has(word)) kind = "keyword";
      else if (types.has(word)) kind = "type";
      else if (functions.has(word) && /^\s*\(/.test(text.slice(end))) kind = "function";
      else continue;
    }
    parts.push({ start: match.index, end, kind });
    if (parts.length > 4000) return null;
    tokens.lastIndex = end;
  }
  return parts;
}

interface Suggestion {
  label: string;
  kind: WordKind | "table" | "view" | "schema" | "column";
  insert: string;
  schema?: string;
  dataType?: string;
  primary?: boolean;
}

function words(list: Set<string>, kind: WordKind): Suggestion[] {
  return Array.from(list, word => {
    const label = kind === "keyword" ? word : word.toLowerCase();
    return { label, kind, insert: label };
  });
}

const vocabulary = [...words(keywords, "keyword"), ...words(functions, "function"), ...words(types, "type")];
const quote = (name: string) => '"' + name.replaceAll('"', '""') + '"';

export function catalogSuggestions(objects: DbObject[]) {
  const schemas = new Set<string>();
  const items: Suggestion[] = [];
  for (const { kind, name, schema } of objects) {
    if (kind === "index") continue;
    if (!schemas.has(schema)) {
      schemas.add(schema);
      items.push({ label: schema, kind: "schema", insert: quote(schema) + "." });
    }
    items.push({ label: name, kind, schema, insert: quote(schema) + "." + quote(name) });
  }
  return items;
}

export function completionSite(text: string, cursor: number, tokens: Token[] | null, explicit: boolean) {
  if (!tokens || tokens.some(t => t.start < cursor && cursor < t.end &&
    (t.kind === "comment" || t.kind === "string" || t.kind === "identifier"))) return null;

  const before = text.slice(Math.max(0, cursor - 256), cursor);
  const prefix = /[\w$\u0080-\uffff]*$/.exec(before)![0];
  const context = before.slice(0, before.length - prefix.length);
  const qualified = context.endsWith(".");
  if (!explicit && !qualified && prefix.length < 2) return null;
  if (/^[\d$]/.test(prefix) || /[\w$\u0080-\uffff]/.test(text.charAt(cursor))) return null;
  return { from: cursor - prefix.length, cursor, prefix, context, qualified };
}

export type CompletionSite = NonNullable<ReturnType<typeof completionSite>>;

export interface CompletionColumn { name: string; dataType?: string }

export function completeColumns(site: CompletionSite, details: { columns: CompletionColumn[]; primaryKey?: string[] }) {
  const match = site.prefix.toLowerCase();
  const options: Suggestion[] = [];
  for (const { name, dataType } of details.columns) {
    if (!name.toLowerCase().startsWith(match)) continue;
    options.push({
      kind: "column", label: name, insert: quote(name), dataType, primary: details.primaryKey?.includes(name),
    });
    if (options.length === 50) break;
  }
  return options.length ? { from: site.from, cursor: site.cursor, options } : null;
}

export function completeSql(text: string, cursor: number, tokens: Token[] | null, catalog: Suggestion[], explicit: boolean) {
  const site = completionSite(text, cursor, tokens, explicit);
  return site && completeCatalog(site, catalog, explicit);
}

export function completeCatalog(site: CompletionSite, catalog: Suggestion[], explicit: boolean) {
  const { prefix, context, qualified, cursor } = site;

  const options: Suggestion[] = [];
  const match = prefix.toLowerCase();
  function add(source: Suggestion[], schema?: string) {
    for (const item of source) {
      if (options.length >= 50) return;
      if (schema !== undefined && item.schema !== schema) continue;
      if (!item.label.toLowerCase().startsWith(match)) continue;
      if (!explicit && !item.schema && item.kind !== "schema" && item.label.toLowerCase() === match) continue;
      options.push(schema === undefined ? item : { ...item, insert: quote(item.label) });
    }
  }
  if (qualified) {
    const name = /(?:"((?:[^"]|"")*)"|([\w$\u0080-\uffff]+))\.$/.exec(context);
    if (!name) return null;
    add(catalog, name[1]?.replaceAll('""', '"') ?? name[2].toLowerCase());
  } else {
    const relation = /\b(?:FROM|JOIN|UPDATE|INTO|TABLE|ONLY)\s+$/i.test(context);
    if (relation) add(catalog);
    if (!options.length) add(vocabulary);
    if (!relation) add(catalog);
  }
  return options.length ? { from: site.from, cursor, options } : null;
}
