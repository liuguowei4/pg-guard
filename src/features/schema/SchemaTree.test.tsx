import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { DbObject } from "../../api/types";
import { SchemaTree } from "./SchemaTree";

const objects: DbObject[] = [
  { schema: "public", kind: "table", name: "accounts", parent: null },
  { schema: "public", kind: "index", name: "ix_email", parent: "accounts" },
  { schema: "audit", kind: "view", name: "accounts", parent: null },
];

function tree(filter: string) {
  return renderToStaticMarkup(
    <SchemaTree profileId="local" objects={objects} filter={filter} onOpen={() => {}} selected={objects[2]} disabled={false} />,
  );
}

it("opens public tables and leaves other schema and object groups collapsed", () => {
  const markup = tree("");
  expect(markup).toContain('title="public.accounts"');
  expect(markup).not.toContain("ix_email");
  expect(markup).not.toContain('title="audit.accounts"');
});

it("expands matching qualified names and searches index parent names", () => {
  const markup = tree("  AuDiT.Acco ");
  expect(markup).toContain('title="audit.accounts"');
  expect(markup).toContain('aria-current="true"');
  expect(markup).not.toContain('title="public"');
  expect(tree("accounts")).toContain("ix_email");
  expect(tree("missing")).toContain("No matching objects");
});
