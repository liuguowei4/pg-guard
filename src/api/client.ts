import { invoke, isTauri } from "@tauri-apps/api/core";
import type {
  ActivitySnapshot, DbObject, DraftPreview, DraftResult, Edit, GrantMinutes, HistoryEntry, Outcome, Profile, TransactionRisk,
  QueryResult, RelationDetails, Table, TransactionOutcome, Warning, WriteGrant,
} from "./types";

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
  unlockWrites: (id: string, minutes: GrantMinutes) => command<WriteGrant>("unlock_writes", {id, minutes}),
  writeStatus: (id: string, grant: string) => command<number>("write_status", {id, grant}),
  lockWrites: (id: string, grant: string) => command<void>("lock_writes", {id, grant}),
  run: (id: string, sql: string, record: boolean, token?: string, transaction = false, grant?: string) =>
    command<Outcome>("run_query", {id, sql, record, token, ...(transaction && {transaction}), ...(grant && {grant})}),
  finishTransaction: (id: string, token: string, commit: boolean, acknowledgedRows?: number) =>
    command<TransactionOutcome>("finish_transaction", {
      id, token, commit, ...(commit && acknowledgedRows != null && {acknowledgedRows}),
    }),
  transactionStatus: (id: string, token: string) => command<number>("transaction_status", {id, token}),
  activity: (id: string, includeSql = false) => command<ActivitySnapshot>("database_activity", {id, includeSql}),
  transactionRisk: (id: string, token: string) => command<TransactionRisk>("transaction_risk", {id, token}),
  cancel: () => command<void>("cancel_query"),
  preview: (id: string, table: Table, primaryKey: string[], edits: Edit[], grant?: string) =>
    command<DraftPreview & {token:string}>("preview_diff", {id, table, primaryKey, edits, ...(grant && {grant})}),
  apply: (id: string, token: string, record: boolean, grant?: string) =>
    command<DraftResult>("apply_diff", {id, token, record, ...(grant && {grant})}),
  history: (id: string) => command<HistoryEntry[]>("query_history", {id}),
  clear: (id: string) => command<void>("clear_history", {id}),
};
