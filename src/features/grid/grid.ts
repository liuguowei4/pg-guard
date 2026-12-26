import type { Edit, QueryResult } from '../../api/types'

type Data = Pick<QueryResult, 'columns' | 'rows'>
export type Cell = { row: number; col: number }
export type Draft = Cell & { value: string | null }
export type Format = 'CSV' | 'JSON'

export function stage(data: Data, drafts: Draft[], change: Draft): Draft[] {
  const rest = drafts.filter(d => d.row !== change.row || d.col !== change.col)
  return data.rows[change.row][change.col] === change.value ? rest : [...rest, change]
}

export function toEdits({ columns, rows }: Data, drafts: Draft[]): Edit[] {
  return drafts.map(({ row, col, value }) => ({
    column: columns[col],
    value,
    original: Object.fromEntries(columns.map((name, i) => [name, rows[row][i]])),
  }))
}

// SELECT a.id, b.id can produce duplicate keys. Preserve all values, including
// columns whose original names already look like generated suffixes.
function uniqueKeys(columns: string[]) {
  const reserved = new Set(columns)
  const counts = new Map<string, number>()
  return columns.map(key => {
    let n = (counts.get(key) ?? 0) + 1
    while (n > 1 && reserved.has(`${key}_${n}`)) n++
    counts.set(key, n)
    return n === 1 ? key : `${key}_${n}`
  })
}

// Like PostgreSQL COPY CSV, distinguish an unquoted NULL from a quoted empty string.
function csvField(value: string | null) {
  if (value === null) return ''
  return !value || /[",\r\n]/.test(value) ? `"${value.replaceAll('"', '""')}"` : value
}

export function exportText({ columns, rows }: Data, format: Format): string {
  if (format === 'CSV') {
    return [columns, ...rows].map(row => row.map(csvField).join(',')).join('\r\n')
  }
  const keys = uniqueKeys(columns)
  return JSON.stringify(rows.map(row => Object.fromEntries(keys.map((key, i) => [key, row[i]]))), null, 2)
}

export const rowHeight = 30

export function visibleRows(count: number, scrollTop: number, height: number) {
  const overscan = 6
  const top = Math.max(0, Math.min(scrollTop, count * rowHeight - height))
  const first = Math.max(0, Math.floor(top / rowHeight) - overscan)
  const end = Math.min(count, Math.ceil((top + height) / rowHeight) + overscan)
  return { first, end }
}
