import { invoke } from "@tauri-apps/api/core";
import { beforeEach, expect, it, vi } from "vitest";
import { api } from "./client";

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: vi.fn(),
}));

beforeEach(() => { vi.clearAllMocks(); });

it("requests a managed transaction and only sends the token and decision to finish", async () => {
  await api.run("local", "UPDATE t SET x=1", false, "review", true);
  await api.transactionStatus("local", "held");
  await api.finishTransaction("local", "held", false);
  expect(invoke).toHaveBeenNthCalledWith(1, "run_query", {id:"local", sql:"UPDATE t SET x=1", record:false, token:"review", transaction:true});
  expect(invoke).toHaveBeenNthCalledWith(2, "transaction_status", {id:"local", token:"held"});
  expect(invoke).toHaveBeenNthCalledWith(3, "finish_transaction", {id:"local", token:"held", commit:false});
});

it.each([false, true])("passes record=%s to both execution paths", async record => {
  await api.run("local", "SELECT 1", record);
  await api.apply("local", "approved", record);

  expect(invoke).toHaveBeenCalledTimes(2);
  expect(invoke).toHaveBeenCalledWith("run_query", { id: "local", sql: "SELECT 1", record, token: undefined });
  expect(invoke).toHaveBeenCalledWith("apply_diff", { id: "local", token: "approved", record });
});

it("only requests a preview until the user confirms the draft", async () => {
  const table = { schema: "public", name: "orders" };
  const edits = [{ column: "status", value: "paid", original: { id: "1", status: "pending" } }];
  await api.preview("local", table, ["id"], edits);

  expect(invoke).toHaveBeenCalledTimes(1);
  expect(invoke).toHaveBeenCalledWith("preview_diff", { id: "local", table, primaryKey: ["id"], edits });
});

it("requests structure by profile and exact schema and relation names without editor SQL", async () => {
  const table = { schema: "a.b", name: 'My "table"' };
  await api.describe("local", table);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("describe_relation", {id: "local", table});
});
