export type Environment = "Local" | "Staging" | "Prod";
export interface Thresholds { notice: number; confirm: number; transaction: number }
export const defaultThresholds: Thresholds = { notice: 10, confirm: 100, transaction: 1000 };
export type GrantMinutes = 0 | 5 | 15 | 30;
export interface WriteGrant { token: string; remainingMs: number; once: boolean }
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
  thresholds?: Thresholds;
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
export interface ImpactRow {
  statement: number;
  command: string;
  estimated: number | null;
  actual: number | null;
  partial: boolean;
  reason: string | null;
}
export interface ActivitySession {
  pid: number;
  user: string | null;
  application: string | null;
  state: string | null;
  queryMs: number | null;
  transactionMs: number | null;
  waitType: string | null;
  waitEvent: string | null;
  blockers: number[];
  sql: string | null;
}
export interface ActivitySnapshot {
  sessions: ActivitySession[];
  limited: boolean;
  truncated: boolean;
}
export interface TransactionRisk {
  pid: number;
  transactionMs: number | null;
  blockedPids: number[];
  limited: boolean;
}
export interface PendingTransaction {
  token: string;
  remainingMs: number;
  affected?: number | null;
  partial?: boolean;
  overLimit?: boolean;
}
export interface DraftPreview { sql: string; rows: number; requiredTransaction: boolean }
export type DraftResult = number | { affected: number; transaction: PendingTransaction };
export type TransactionOutcome = "committed" | "rolledBack" | "expired" | { rejected: string };
export interface StatementResult extends QueryResult { command: string | null }
export interface StatementSource {
  statement: number;
  command: string | null;
  sql: string;
}
export type ResultItem = StatementResult | (StatementSource & { status: "failed" | "skipped" });
export type Outcome = { status: "complete"; results: StatementResult[]; transaction?: PendingTransaction | null; notices?: Warning[]; impact?: ImpactRow[] }
  | { status: "failed"; results: StatementResult[]; error: string; failed: StatementSource | null; skipped: StatementSource[]; managed?: boolean }
  | { status: "warning"; warnings: Warning[]; notices?: Warning[]; estimates: Estimate[]; canTransact: boolean; requiredTransaction?: boolean; token: string };
