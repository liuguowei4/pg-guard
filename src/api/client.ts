import { invoke, isTauri } from "@tauri-apps/api/core";
import type { DbObject, Edit, HistoryEntry, Outcome, Profile, QueryResult, RelationDetails, Table, TransactionOutcome, Warning } from "./types";

export const desktop = isTauri();
const command = <T>(name: string, args?: Record<string, unknown>) =>
  desktop ? invoke<T>(name, args) : Promise.reject(new Error("Open PG Guard with npm run tauri dev to use local connections."));

export const api = {
  inspect: (sql: string) => command<Warning[]>("inspect_sql", {sql}),
  list: () => desktop ? command<Profile[]>("list_profiles") : Promise.resolve([] as Profile[]),
  save: (profile: Profile, password: string | null) => command<Profile>("save_profile", {profile, password}),
  test: (profile: Profile, password: string | null) => command<void>("test_profile", {profile, password}),
  delete: (id: string) => command<void>("delete_profile", {id}),
  objects: (id: string) => command<DbObject[]>("list_objects", {id}),
  describe: (id: string, { schema, name }: Table) =>
    command<RelationDetails>("describe_relation", {id, table: { schema, name }}),
  browse: (id: string, table: Table, index = false) => command<QueryResult>("browse_table", {id, table, index}),
  run: (id: string, sql: string, record: boolean, token?: string, transaction = false) =>
    command<Outcome>("run_query", {id, sql, record, token, ...(transaction && {transaction})}),
  finishTransaction: (id: string, token: string, commit: boolean) =>
    command<TransactionOutcome>("finish_transaction", {id, token, commit}),
  transactionStatus: (id: string, token: string) => command<number>("transaction_status", {id, token}),
  cancel: () => command<void>("cancel_query"),
  preview: (id: string, table: Table, primaryKey: string[], edits: Edit[]) =>
    command<{sql:string;token:string}>("preview_diff", {id, table, primaryKey, edits}),
  apply: (id: string, token: string, record: boolean) => command<number>("apply_diff", {id, token, record}),
  history: (id: string) => command<HistoryEntry[]>("query_history", {id}),
  clear: (id: string) => command<void>("clear_history", {id}),
};
