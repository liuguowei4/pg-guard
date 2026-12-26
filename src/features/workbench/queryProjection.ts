import type { DbObject } from "../../api/types";
import type { CompletionColumn } from "./sqlLanguage";

// Unquoted words have already been case-folded by the editor lexer.
export function identifier(word?: string) {
  if (!word) return;
  if (word.startsWith('"')) return word.slice(1, -1).replaceAll('""', '"');
  if (/^[a-z_\u0080-\uffff]/.test(word)) return word;
}

interface Target {
  name?: string;
  qualifier?: string;
  column?: string;
  star?: boolean;
}
interface Input {
  qualifier?: string;
  source?: ColumnSource;
  using?: string[];
}
export interface Projection {
  kind: "projection";
  name: string;
  targets: Target[];
  inputs: Input[];
  aliases: string[];
}
export type ColumnSource = DbObject | Projection;

const notAliases = new Set("end null true false unknown is in like ilike and or when then else between distinct over collate zone".split(" "));
const operators = new Set("and or is not like ilike between then else when collate over at time zone distinct from".split(" "));
const literals = new Set(["null", "true", "false", "unknown"]);

function reference(words: string[]) {
  return words.length % 2 === 1 && words.every((word, i) => i % 2 ? word === "." : !!identifier(word));
}

// Parenthesized expressions are a single token here. Only a simple column
// reference inherits a type. An expression can still provide an output label.
function target(words: string[]): Target {
  let alias: string | undefined;
  const last = words.at(-1)!;
  const previous = words.at(-2)!;
  if (previous === "as") {
    alias = identifier(last);
    words = words.slice(0, -2);
  } else if (identifier(last) && !notAliases.has(last) && !operators.has(previous) &&
    (identifier(previous) || previous === "()" || previous === "?" || previous === "]")) {
    alias = identifier(last);
    words = words.slice(0, -1);
  }

  const field = words.at(-1);
  const qualifier = identifier(words.at(-3));
  if (field === "*" && (words.length === 1 || (words.at(-2) === "." && reference(words.slice(0, -2)))))
    return { star: true, qualifier };
  if (reference(words) && !literals.has(words[0])) {
    const column = identifier(field);
    return { name: alias ?? column, column, qualifier };
  }
  if (alias) return { name: alias };
  // A cast on a column keeps its name but changes its type.
  const cast = words.indexOf(":");
  if (cast > 0 && words[cast + 1] === ":" && reference(words.slice(0, cast)) &&
    !literals.has(words[0]) && identifier(words[cast + 2]) &&
    words.slice(cast + 3).every(w => ["()", "[", "]", "."].includes(w) || identifier(w)))
    return { name: identifier(words[cast - 1]) };
  // PostgreSQL labels a plain function call with its unqualified function name.
  if (field === "()" && (words.length === 2 || (words.length === 4 && words[1] === ".")) &&
    !["cast", "array", "exists"].includes(previous)) return { name: identifier(previous) };
  return {};
}

const endings = new Set("into where group having window order limit offset fetch for union intersect except".split(" "));

export function selectTargets(words: string[]) {
  // INSERT ... SELECT exposes RETURNING, not its input SELECT. In set
  // operations the leftmost SELECT supplies the output names.
  const returning = words.indexOf("returning");
  const command = words.find(word => ["select", "update", "insert", "delete", "merge"].includes(word));
  if (returning < 0 && command !== "select") return [];
  let start = (returning < 0 ? words.indexOf("select") : returning) + 1;
  if (words[start] === "all") start++;
  else if (words[start] === "distinct") start += words[start + 1] === "on" ? 3 : 1;
  const targets: Target[] = [];
  let brackets = 0;
  for (let i = start; i <= words.length; i++) {
    const word = words[i];
    if (word === "[") brackets++;
    if (word === "]") brackets--;
    if (brackets > 0) continue;
    const end = i === words.length || endings.has(word) || (word === "from" && words[i - 1] !== "distinct");
    if (!end && word !== ",") continue;
    if (i > start) targets.push(target(words.slice(start, i)));
    if (end) break;
    start = i + 1;
  }
  return targets;
}

// Traverse the compiled query once per request, including shared CTEs only once.
export function baseTables(source: ColumnSource) {
  const visited = new Set<ColumnSource>();
  const tables: DbObject[] = [];
  function visit(s: ColumnSource) {
    if (visited.has(s)) return;
    visited.add(s);
    if (s.kind !== "projection") tables.push(s);
    else for (const input of s.inputs) if (input.source) visit(input.source);
  }
  visit(source);
  return tables;
}

// Keep a slot for anonymous expressions so positional aliases stay aligned.
type Slot = CompletionColumn | undefined;

function joined(left: Slot[], right: Slot[], using: string[]) {
  const keys = new Set(using);
  const columns = using.map(name => ({ name }));
  const rest = [...left, ...right].filter(c => !c || !keys.has(c.name));
  return [...columns, ...rest];
}

export function projectedColumns(query: Projection, read: (table: DbObject) => CompletionColumn[]) {
  const cache = new Map<Projection, Slot[]>();
  // A chain of repeated stars can grow exponentially even in a tiny query.
  let remaining = 16_384;
  function expand(q: Projection): Slot[] {
    const cached = cache.get(q);
    if (cached) return cached;
    const inputs = q.inputs.map(({ qualifier, source, using }) => ({
      qualifier, using, columns: !source ? [] : source.kind === "projection" ? expand(source) : read(source),
    }));
    const output: Slot[] = [];
    for (const { column, name, qualifier, star } of q.targets) {
      if (remaining <= 0) break;
      const matching = qualifier ? inputs.filter(i => i.qualifier === qualifier) : inputs;
      if (star) {
        let fields: Slot[] = [];
        for (const input of matching) {
          if ((remaining -= input.columns.length) < 0) break;
          if (!qualifier && input.using) fields = joined(fields, input.columns, input.using);
          else fields.push(...input.columns);
        }
        output.push(...fields);
      } else {
        const types = column ? matching.flatMap(i => i.columns.filter(c => c?.name === column)) : [];
        output.push(name ? { name, dataType: types.length === 1 ? types[0]?.dataType : undefined } : undefined);
        remaining--;
      }
    }
    q.aliases.forEach((name, i) => { output[i] = { name, dataType: output[i]?.dataType }; });
    cache.set(q, output);
    return output;
  }

  const columns = expand(query);
  // An ambiguous name such as d.id after SELECT a.*, b.* cannot be inserted safely.
  const seen = new Set<string>();
  const duplicates = new Set<string>();
  for (const c of columns) {
    if (!c) continue;
    if (seen.has(c.name)) duplicates.add(c.name);
    seen.add(c.name);
  }
  return columns.filter((c): c is CompletionColumn => !!c && !duplicates.has(c.name));
}
