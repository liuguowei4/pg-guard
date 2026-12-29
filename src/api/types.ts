export type Environment = "Local" | "Staging" | "Prod";
export interface Profile {
  id: string;
  name: string;
  group: string;
  host: string;
  port: number;
  database: string;
  user: string;
  tls: boolean;
  environment: Environment;
  guard: boolean;
  readOnly: boolean;
  hasPassword: boolean;
}
export interface Table { schema: string; name: string }
export interface DbObject extends Table { kind: "table" | "view" | "index"; parent: string | null }
export interface ColumnInfo {
  name: string;
  dataType: string;
  notNull: boolean;
  defaultExpression: string | null;
  identity: "ALWAYS" | "BY DEFAULT" | null;
  generated: boolean;
  comment: string | null;
}
export interface IndexInfo {
  name: string;
  method: string;
  primary: boolean;
  unique: boolean;
  valid: boolean;
  definition: string;
}
export interface ConstraintInfo {
  name: string;
  kind: string;
  definition: string;
  validated: boolean;
}
export interface RelationDetails {
  comment: string | null;
  columns: ColumnInfo[];
  primaryKey: string[];
  indexes: IndexInfo[];
  constraints: ConstraintInfo[];
}
export interface QueryResult {
  columns: string[];
  rows: (string | null)[][];
  affected: number;
  truncated: boolean;
  editable: { table: Table; primaryKey: string[]; writable: string[] } | null;
}
export interface Edit { column: string; value: string | null; original: Record<string, string | null> }
export interface HistoryEntry {
  id: number;
  source: "editor" | "draftDiff";
  sql: string;
  timestamp: string;
  durationMs: number;
  success: boolean;
}
export interface Warning { code: string; message: string; statement: number }
export interface Estimate { statement: number; rows: number | null; reason: string | null }
export interface PendingTransaction { token: string; remainingMs: number }
export type TransactionOutcome = "committed" | "rolledBack" | "expired" | { rejected: string };
export interface StatementResult extends QueryResult { command: string | null }
export interface StatementSource {
  statement: number;
  command: string | null;
  sql: string;
}
export type ResultItem = StatementResult | (StatementSource & { status: "failed" | "skipped" });
export type Outcome = { status: "complete"; results: StatementResult[]; transaction?: PendingTransaction | null }
  | { status: "failed"; results: StatementResult[]; error: string; failed: StatementSource | null; skipped: StatementSource[] }
  | { status: "warning"; warnings: Warning[]; estimates: Estimate[]; canTransact: boolean; token: string };
