import type { DbObject } from "../../api/types";
import type { CompletionSite, Token } from "./sqlLanguage";
import { identifier, selectTargets, type ColumnSource, type Projection } from "./queryProjection";

interface Scope {
  words: string[];
  position: number;
  parent?: Scope;
  index: number;
  children: Map<number, Scope>;
}
interface Source {
  name?: string;
  schema?: string;
  alias?: string;
  query?: Scope;
  aliases?: string[];
  using?: string[];
}

function newScope(parent?: Scope): Scope {
  return { words: [], position: 0, parent, index: parent?.words.length ?? 0, children: new Map() };
}

// Parentheses occupy one word in the parent. Retain their contents separately
// so a derived table can expose its projection without leaking internal aliases.
function scopeAt(text: string, offset: number, tokens: Token[]) {
  const lex = /[a-zA-Z_\u0080-\uffff][\w$\u0080-\uffff]*|\S/g;
  let scope = newScope();
  let target: Scope | undefined;
  let next = 0;
  let match;
  while ((match = lex.exec(text))) {
    if (!target && match.index >= offset) {
      target = scope;
      scope.position = scope.words.length;
    }
    while (next < tokens.length && tokens[next].start < match.index) next++;
    const token = tokens[next];
    let word = match[0];
    if (token?.start === match.index) {
      lex.lastIndex = token.end;
      if (token.kind === "comment") continue;
      if (token.kind === "string" || token.kind === "number") word = "?";
      if (token.kind === "identifier") word = text.slice(token.start, token.end);
    }
    if (word === ";") {
      if (target) break;
      scope = newScope();
    } else if (word === "(") {
      if (!target) scope.position = scope.words.length;
      const child = newScope(scope);
      scope.children.set(child.index, child);
      scope.words.push("()");
      scope = child;
    } else if (word === ")") {
      scope = scope.parent ?? scope;
    } else {
      scope.words.push(word.startsWith('"') ? word : word.replace(/[A-Z]/g, c => c.toLowerCase()));
    }
  }
  if (target) return target;
  scope.position = scope.words.length;
  return scope;
}

const clauses = new Set("where group order having limit offset window returning union except intersect fetch for set values".split(" "));
const nonAliases = new Set([...clauses, ..."on using join left right inner outer full natural cross as from into tablesample".split(" ")]);
const sources = new Set(["from", "join", "update", "into", "using"]);

function names(list?: Scope) {
  return list?.words.flatMap(word => identifier(word) ?? []) ?? [];
}

function relations(scope: Scope) {
  const { words, position } = scope;
  const result: Source[] = [];
  let inFrom = false;
  for (let i = 0; i < words.length; i++) {
    const word = words[i];
    if (word === "union" || word === "except" || word === "intersect") {
      if (i > position) break;
      result.length = 0;
    }
    if (clauses.has(word)) inFrom = false;
    if (word === "from" && words[i - 1] === "distinct") continue;
    if (word === "from") inFrom = true;
    if (!sources.has(word) && !(inFrom && word === ",")) continue;
    if (word === "using" && words[i + 1] === "()") {
      if (result.length) result[result.length - 1].using = names(scope.children.get(i + 1));
      continue;
    }
    let j = i + 1;
    if (words[j] === "only" || words[j] === "lateral") j++;
    const query = scope.children.get(j);
    let name = identifier(words[j]);
    if (!name && words[j] !== "()") continue;
    j++;
    let schema: string | undefined;
    if (words[j] === ".") {
      schema = name;
      name = identifier(words[j + 1]);
      j += 2;
    }
    // A set-returning function is not a catalog table of the same name.
    if (words[j] === "()" && word !== "into") { name = undefined; j++; }
    if (words[j] === "*") j++;
    const alias = words[j] === "as" ? identifier(words[++j]) :
      nonAliases.has(words[j]) ? undefined : identifier(words[j]);
    const aliases = alias && word !== "into" ? names(scope.children.get(j + 1)) : [];
    result.push({ name, schema, alias, query, aliases });
  }
  return result;
}

function definitions(scope: Scope) {
  const { words, children } = scope;
  const ctes = new Map<string, { query: Scope; aliases: string[] }>();
  if (words[0] !== "with") return ctes;
  let i = words[1] === "recursive" ? 2 : 1;
  while (i < words.length) {
    const name = identifier(words[i++]);
    if (!name) break;
    const aliases = words[i] === "()" ? names(children.get(i++)) : [];
    if (words[i++] !== "as") break;
    if (words[i] === "not") i++;
    if (words[i] === "materialized") i++;
    const query = children.get(i++);
    if (!query) break;
    ctes.set(name, { query, aliases });
    if (words[i++] !== ",") break;
  }
  return ctes;
}

export function columnSource(text: string, site: CompletionSite, tokens: Token[], objects: DbObject[]): ColumnSource | undefined {
  const scope = scopeAt(text, site.qualified ? site.from - 1 : site.from, tokens);
  const { words, position } = scope;
  const qualifier = site.qualified ? identifier(words[position - 1]) : undefined;
  const schema = site.qualified && words[position - 2] === "." ? identifier(words[position - 3]) : undefined;
  if (site.qualified && !qualifier) return;
  // In a relation position public. must still offer tables, not columns.
  const previous = words[position - (site.qualified ? (schema ? 4 : 2) : 1)];
  if (sources.has(previous) || previous === "only" || previous === "table") return;

  const ctes = new Map<Scope, ReturnType<typeof definitions>>();
  function localCtes(layer: Scope) {
    if (!ctes.has(layer)) ctes.set(layer, definitions(layer));
    return ctes.get(layer)!;
  }

  function findCte(layer: Scope, name: string) {
    let before = Infinity;
    for (let s: Scope | undefined = layer; s; s = s.parent) {
      const cte = localCtes(s).get(name);
      // A non-recursive WITH item can only see earlier siblings.
      if (cte && (cte.query.index < before || s.words[1] === "recursive")) return cte;
      before = s.index;
    }
  }

  const compiled = new Map<Scope, Projection | undefined>();
  function project(query: Scope, name: string, aliases: string[], depth: number) {
    if (compiled.has(query)) return compiled.get(query);
    compiled.set(query, undefined); // Break recursive references while compiling.
    const targets = selectTargets(query.words);
    const qualifiers = new Set(targets.filter(t => t.column || t.star).map(t => t.qualifier));
    const returning = query.words.includes("returning");
    const inputs = relations(query).flatMap((t, i) => {
      const qualifier = t.alias ?? t.name;
      // RETURNING * expands just the relation being modified.
      if (!qualifiers.has(qualifier) && !(qualifiers.has(undefined) && (!returning || i === 0))) return [];
      return [{ qualifier, source: resolve(query, t, depth + 1), using: t.using }];
    });
    const result: Projection = { kind: "projection", name, targets, inputs, aliases };
    compiled.set(query, result);
    return result;
  }

  function resolve(layer: Scope, source: Source, depth = 0): ColumnSource | undefined {
    if (depth > 48) return;
    const { name, alias, aliases, query, schema } = source;
    if (query) return project(query, alias ?? "", aliases ?? [], depth);
    if (!name) return;
    const cte = !schema && findCte(layer, name);
    let resolved: ColumnSource | undefined;
    if (cte) {
      resolved = project(cte.query, name, cte.aliases, depth);
    } else {
      // The catalog doesn't encode search_path. Never guess between schemas.
      const matches = objects.filter(rel => rel.kind !== "index" && rel.name === name &&
        (!schema || rel.schema === schema));
      if (matches.length === 1) resolved = matches[0];
    }
    if (!aliases?.length) return resolved;
    return { kind: "projection", name: alias ?? name, targets: [{ star: true }], inputs: [{ source: resolved }], aliases };
  }

  let child: Scope | undefined;
  for (let layer: Scope | undefined = scope; layer; layer = layer.parent) {
    let tables = relations(layer);
    if (child) {
      const derived = tables.findIndex(t => t.query === child);
      if (derived >= 0) {
        // Only LATERAL can reference preceding FROM items at this level.
        if (layer.words[child.index - 1] !== "lateral") break;
        tables = tables.slice(0, derived);
      }
    }
    if (tables.length && !qualifier) return tables.length === 1 ? resolve(layer, tables[0]) : undefined;
    const matches = tables.filter(t => schema
      ? !t.alias && t.name === qualifier && t.schema === schema
      : (t.alias ?? t.name) === qualifier);
    if (matches.length) return matches.length === 1 ? resolve(layer, matches[0]) : undefined;
    // The outer SELECT's aliases are not visible inside WITH definitions.
    if (layer.parent && [...localCtes(layer.parent).values()].some(cte => cte.query === layer)) break;
    child = layer;
  }
  if (!qualifier || (!schema && objects.some(o => o.schema === qualifier))) return;
  // A fully typed relation can also be completed before adding FROM.
  if (!relations(scope).length) return resolve(scope, { schema, name: qualifier });
}
