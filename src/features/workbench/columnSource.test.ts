import { expect, it } from "vitest";
import type { DbObject, RelationDetails } from "../../api/types";
import { columnSource } from "./columnSource";
import { baseTables, projectedColumns } from "./queryProjection";
import { completeColumns, completionSite, sqlTokens } from "./sqlLanguage";

const orders: DbObject = { schema: "public", name: "orders", kind: "table", parent: null };
const products = { ...orders, name: "products" };
const view: DbObject = { ...orders, name: 'Order" summary', schema: "BI.data", kind: "view" };
const objects: DbObject[] = [orders, products, view, { ...orders, kind: "index", name: "idx" }];

function source(marked: string, catalog = objects) {
  const cursor = marked.indexOf("|");
  const text = marked.replace("|", "");
  const tokens = sqlTokens(text);
  const site = completionSite(text, cursor, tokens, true);
  return tokens && site ? columnSource(text, site, tokens, catalog) : undefined;
}

it.each([
  "SELECT o.| FROM orders o",
  "SELECT O.Am| FROM ONLY public.orders AS o;",
  'SELECT "O".| FROM "public"."orders" "O"',
  "SELECT * FROM orders o LEFT JOIN products AS p ON o.product_id = p.product_id WHERE o.|",
  "SELECT * FROM public.orders, public.products p WHERE orders.|",
  "SELECT * FROM orders WHERE orders.|",
  "SELECT public.orders.|",
  "SELECT * FROM orders AS o WHERE coalesce(o.|, 0) > 0",
  "UPDATE ONLY orders o SET status = 'paid' WHERE o.|",
  "DELETE FROM orders AS o WHERE o.|",
  "SELECT * FROM products o; SELECT o.| FROM orders o; SELECT * FROM products o",
  "SELECT o.| FROM orders AS o UNION ALL SELECT * FROM products AS o",
  "SELECT o.| FROM orders o WHERE EXISTS (SELECT 1 FROM products o)",
  "SELECT * FROM orders o WHERE EXISTS (SELECT o.| FROM products p)",
  "SELECT * FROM orders o CROSS JOIN LATERAL (SELECT o.|) d",
  "SELECT 'FROM products o;', $$; from products o$$, o.| /* FROM products o */ FROM orders -- xx\n o",
  "SELECT am| FROM public.orders o",
])("resolves the local orders source in %s", sql => {
  expect(source(sql)).toEqual(orders);
});

it("resolves JOIN aliases independently, supports views and gives inner aliases precedence", () => {
  expect(source("SELECT p.| FROM orders o JOIN products p ON p.id = o.id")).toEqual(products);
  expect(source("SELECT * FROM orders o WHERE EXISTS (SELECT o.| FROM products o)")).toEqual(products);
  expect(source('SELECT "A.B".| FROM "BI.data"."Order"" summary" AS "A.B"')).toEqual(view);
  expect(source("SELECT 1 FROM products o UNION SELECT o.| FROM orders o")).toEqual(orders);
});

it.each([
  "SELECT o.| FROM products p", "SELECT * FROM orders o; SELECT o.|", "SELECT * FROM public.|",
  "SELECT o.| FROM orders o JOIN products o ON true", "SELECT | FROM orders o JOIN products p ON true",
  'SELECT o.| FROM orders "O"', "SELECT idx.|", "SELECT orders.| FROM orders AS o",
  "SELECT * FROM orders o WHERE 'o.|'", "SELECT * FROM orders o WHERE $$o.|$$",
  "SELECT * FROM orders o /* outer /* o.| */ */", "SELECT * FROM orders o -- o.|",
  "WITH x AS (SELECT o.| FROM products p) SELECT * FROM orders o",
  "WITH x AS (SELECT 1 AS id) SELECT * FROM x; SELECT x.|",
  "SELECT o.| FROM (SELECT o.* FROM orders o) AS d",
  "SELECT * FROM (SELECT id, d.| FROM orders o) AS d",
  "SELECT * FROM orders o CROSS JOIN (SELECT o.|) d",
])("avoids misleading column candidates for %s", sql => {
  expect(source(sql)).toBeUndefined();
});

const fields = (table: DbObject) => (table === orders
  ? [{ name: "id", dataType: "integer" }, { name: "amount", dataType: "numeric" }]
  : [{ name: "id", dataType: "integer" }, { name: "sku", dataType: "text" }]);

function projected(sql: string) {
  const result = source(sql);
  if (result?.kind !== "projection") throw new Error("Expected a CTE or derived table");
  return projectedColumns(result, fields);
}

it.each([
  ["SELECT o.| FROM (SELECT 1 FROM orders o) o", []],
  ["WITH orders AS (SELECT 1) SELECT o.| FROM orders o", []],
  ["WITH recent AS (SELECT id AS oid, amount gross FROM orders) SELECT r.| FROM recent r", ["oid", "gross"]],
  ["WITH orders AS (SELECT * FROM orders) SELECT orders.| FROM orders", ["id", "amount"]],
  ['WITH "t.X" ("First Name") AS NOT MATERIALIZED (SELECT 1, id, amount AS "A""B" FROM orders) SELECT "t.X".| FROM "t.X"',
    ["First Name", "id", 'A"B']],
  ["WITH a(x) AS (SELECT 1), b AS MATERIALIZED (SELECT a.*, 2 AS y FROM a) SELECT b.| FROM b", ["x", "y"]],
  ["WITH a AS (SELECT 1 AS x), b AS (SELECT a.| FROM a) SELECT * FROM b", ["x"]],
  ["WITH x AS (SELECT 1 AS outer_name) SELECT a.| FROM (WITH x AS (SELECT 2 AS inner_name) SELECT * FROM x) a", ["inner_name"]],
  ["SELECT d.| FROM (SELECT DISTINCT ON (id) o.id, COALESCE(amount, 0) AS bill FROM orders o) d", ["id", "bill"]],
  ["SELECT * FROM (SELECT 1, id, amount FROM orders) AS d(n, identifier) WHERE d.|", ["n", "identifier", "amount"]],
  ["SELECT d.| FROM (SELECT p.*, o.amount AS total FROM products p JOIN orders o USING (id)) d", ["id", "sku", "total"]],
  ["SELECT d.| FROM (SELECT * FROM orders o JOIN products p USING (id)) d", ["id", "amount", "sku"]],
  ["SELECT d.| FROM (SELECT * FROM orders o CROSS JOIN products p) d", ["amount", "sku"]],
  ["SELECT d.| FROM (SELECT count(*), sum(amount) AS total, round(avg(amount), 2) mean FROM orders) d",
    ["count", "total", "mean"]],
  ["SELECT d.| FROM (SELECT id + amount, CASE WHEN amount > 0 THEN 'a,b' END AS kind, $$as nope, 1;$$ label, /* x */ id FROM orders) d",
    ["kind", "label", "id"]],
  ["SELECT d.| FROM (SELECT 1 a, ARRAY[1, 2] AS arr UNION ALL SELECT 2 b, ARRAY[2, 3]) d", ["a", "arr"]],
  ["WITH RECURSIVE nums(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM nums WHERE n < 3) SELECT n.| FROM nums n", ["n"]],
  ["WITH RECURSIVE bad AS (SELECT * FROM bad) SELECT b.| FROM bad b", []],
  ["WITH r AS (SELECT * FROM orders) SELECT | FROM r", ["id", "amount"]],
  ["SELECT d.| FROM (SELECT 1 AS x, 2 AS x, 3 AS y) d", ["y"]],
  ["SELECT d.| FROM (SELECT o.amount::text, NULL, TRUE, 1 AS ok FROM orders o) d", ["amount", "ok"]],
  ["WITH changed AS (INSERT INTO orders (id) SELECT id FROM products RETURNING id AS oid) SELECT c.| FROM changed c", ["oid"]],
  ["WITH changed AS (UPDATE orders SET amount = 0 FROM products RETURNING *) SELECT c.| FROM changed c", ["id", "amount"]],
  ["WITH changed AS (DELETE FROM orders RETURNING id, amount AS bill) SELECT c.| FROM changed c", ["id", "bill"]],
  ['WITH x AS (SELECT 1 AS "*", 2 AS v) SELECT d.| FROM (SELECT x."*" FROM x) d', ["*"]],
] as const)("projects only the addressable output names in %s", (sql, expected) => {
  expect(projected(sql).map(c => c.name)).toEqual(expected);
});

it("propagates direct types across levels and resolves only referenced catalog objects", () => {
  const sql = "WITH o AS (SELECT a.id AS oid, a.amount FROM orders a JOIN products p ON true) " +
    "SELECT d.| FROM (SELECT o.*, o.amount * 2 AS total FROM o) d";
  expect(baseTables(source(sql)!)).toEqual([orders]);
  expect(projected(sql)).toEqual([
    { name: "oid", dataType: "integer" }, { name: "amount", dataType: "numeric" }, { name: "total" },
  ]);
});

it("uses the physical table for a schema-qualified reference that bypasses a CTE", () => {
  expect(source("WITH orders AS (SELECT 1 AS fake) SELECT o.| FROM public.orders AS o")).toEqual(orders);
});

it("requires the schema when an unqualified name is ambiguous", () => {
  const audit = { ...orders, schema: "audit" };
  const catalog = [...objects, audit];
  expect(source("SELECT o.| FROM orders o", catalog)).toBeUndefined();
  expect(source("SELECT o.| FROM audit.orders o", catalog)).toEqual(audit);
});

it("escapes column names and preserves the qualifier, type and primary-key status", () => {
  const column = { name: 'Odd"name', dataType: "text", notNull: true, comment: null, identity: null,
    defaultExpression: null, generated: false };
  const data: RelationDetails = { primaryKey: [column.name], columns: [column], indexes: [], constraints: [], comment: null };
  const sql = "SELECT o.od";
  const site = completionSite(sql, sql.length, sqlTokens(sql), false)!;
  const result = completeColumns(site, data)!;
  expect(result.options[0]).toMatchObject({ dataType: "text", primary: true, kind: "column" });
  expect(sql.slice(0, result.from) + result.options[0].insert).toBe('SELECT o."Odd""name"');
});
