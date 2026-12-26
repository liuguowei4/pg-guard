import { expect, it } from "vitest";
import { catalogSuggestions, completeSql, sqlTokens } from "./sqlLanguage";

const catalog = catalogSuggestions([
  { schema: "public", name: "orders", kind: "table", parent: null },
  { schema: "public", name: "orders_pkey", kind: "index", parent: "orders" },
  { schema: 'BI" reports', name: 'order" summary', kind: "view", parent: null },
]);

function suggestions(sql: string, explicit = false) {
  return completeSql(sql, sql.length, sqlTokens(sql), catalog, explicit)?.options.map(o => o.insert);
}

it("distinguishes PostgreSQL types, functions, strings, quoted identifiers and nested comments", () => {
  const sql = `SELECT count(*), 'count'::jsonb, "count", $body$ DELETE $body$, 1e-4 /* /* x */ SELECT */;`
  expect(sqlTokens(sql)?.map(t => t.kind)).toEqual([
    "keyword", "function", "string", "type", "identifier", "string", "number", "comment",
  ]);
  expect(sqlTokens("a".repeat(200001))).toBeNull();
});

it.each(["-- sel", "SELECT 'it''s sel", 'SELECT "sel', "/* /* nested */ sel", "DO $fn$ sel", "SELECT E'a\\'sel"])(
  "keeps suggestions out of %s", sql => {
    expect(suggestions(sql, true)).toBeUndefined();
  },
);

it("matches keywords, functions and types case-insensitively after closed comments and quotes", () => {
  expect(suggestions("-- ignored\nsel")).toEqual(["SELECT"]);
  expect(suggestions("/* ignored */ SELECT JSonb_b")).toEqual(["jsonb_build_object"]);
  expect(suggestions("SELECT $$ignored$$::timesta")).toContain("timestamptz");
  expect(suggestions("s")).toBeUndefined();
  expect(suggestions("s", true)).toContain("SELECT");
});

it("quotes each identifier, scopes schema matches, and excludes indexes", () => {
  expect(suggestions("SELECT * FROM ord")).toEqual(['"public"."orders"', '"BI"" reports"."order"" summary"']);
  expect(suggestions("SELECT * FROM PUBLIC.")).toEqual(['"orders"']);
  expect(suggestions('SELECT * FROM "BI"" reports".or')).toEqual(['"order"" summary"']);
  expect(suggestions("SELECT * FROM unknown.")).toBeUndefined();
  expect(completeSql("SELECT * FROM public.", 21, [], [], true)).toBeNull();
});
