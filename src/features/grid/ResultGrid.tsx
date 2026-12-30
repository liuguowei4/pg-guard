import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { ArrowRight, Check, Copy, FileDiff, KeyRound, LockKeyhole, Pencil, Undo2 } from 'lucide-react'
import type { DraftPreview, Edit, QueryResult, Table } from '../../api/types'
import { exportText, rowHeight, stage, toEdits, visibleRows, type Cell, type Draft, type Format } from './grid'
import './grid.css'

type Props = {
  result: QueryResult
  summary: string
  readOnly: boolean
  onPreview: (edits: Edit[]) => Promise<DraftPreview>
  onApply: (edits: Edit[]) => Promise<void>
  onDirtyChange: (dirty: boolean) => void
}

export function ResultGrid({ result, summary, readOnly, onPreview, onApply, onDirtyChange }: Props) {
  const [drafts, setDrafts] = useState<Draft[]>([])
  const [editing, setEditing] = useState<Draft | null>(null)
  const [review, setReview] = useState<{ edits: Edit[]; preview: Promise<DraftPreview> } | null>(null)
  const [feedback, setFeedback] = useState('')
  const editable = !readOnly && result.editable?.writable.length ? result.editable : null

  // Keep staged edits in memory on expiry but never reopen an old preview
  // or submit its confirmation after a new grant is issued.
  useEffect(() => {
    if (readOnly) { setEditing(null); setReview(null) }
  }, [readOnly])

  useEffect(() => {
    if (!feedback) return
    const timer = window.setTimeout(() => setFeedback(''), 3500)
    return () => window.clearTimeout(timer)
  }, [feedback])

  async function copy(format: Format) {
    try {
      await navigator.clipboard.writeText(exportText(result, format))
      const count = result.rows.length
      setFeedback(`Copied ${count.toLocaleString()} row${count === 1 ? '' : 's'} as ${format}`)
    } catch {
      setFeedback('Unable to copy. Check clipboard access.')
    }
  }

  function updateDrafts(next: Draft[]) {
    setDrafts(next)
    onDirtyChange(next.length > 0)
  }

  function reviewDrafts() {
    const edits = toEdits(result, drafts)
    setReview({ edits, preview: onPreview(edits) })
  }

  if (!result.columns.length) {
    return <div className="pg-grid-empty">Statement completed · {summary}</div>
  }

  return <div className="pg-grid">
    <div className="pg-grid-tools">
      {drafts.length ? <>
        <button className="pg-grid-primary" disabled={!editable} onClick={reviewDrafts}>
          <FileDiff size={14} /> Review SQL ({drafts.length})
        </button>
        <button onClick={() => updateDrafts([])}><Undo2 size={14} /> Discard all</button>
        {readOnly && <span>Unlock writes to review</span>}
      </> : editable ?
        <span><Pencil size={13} /> Double-click a cell to edit</span> :
        <span title={readOnly ? 'This connection is read-only' : 'Open a table with a primary key to edit rows'}>
          <LockKeyhole size={13} /> Read-only result
        </span>}
      <div className="pg-grid-copy">
        {(['CSV', 'JSON'] as const).map(format => <button key={format} aria-label={`Copy ${format}`}
          title={`Copy all loaded rows as ${format} (excludes drafts)`} onClick={() => copy(format)}>
          <Copy size={13} /> {format}
        </button>)}
      </div>
    </div>
    <Rows result={result} writable={editable?.writable} drafts={drafts} onEdit={setEditing} />
    {feedback && <div className="pg-grid-feedback" role="status">{feedback}</div>}
    {editing && editable && <CellEditor
      name={result.columns[editing.col]} value={editing.value} original={result.rows[editing.row][editing.col]}
      onCancel={() => setEditing(null)} onStage={value => {
        updateDrafts(stage(result, drafts, { ...editing, value }))
        setEditing(null)
      }} />}
    {review && editable && <Review
      table={editable.table} {...review} onApply={onApply}
      onCancel={() => setReview(null)} onSuccess={() => {
        setReview(null)
        updateDrafts([])
      }} />}
  </div>
}

type RowsProps = Pick<Props, 'result'> & {
  writable?: string[]
  drafts: Draft[]
  onEdit: (draft: Draft) => void
}

function Rows({ result, writable, drafts, onEdit }: RowsProps) {
  const { columns, rows, editable } = result
  const view = useRef<HTMLDivElement>(null)
  const [selection, select] = useState<Cell>({ row: 0, col: 0 })
  const [range, setRange] = useState(() => visibleRows(rows.length, 0, 400))
  const changes = useMemo(() => new Map(drafts.map(d => [d.row * columns.length + d.col, d])), [drafts, columns])
  const widths = useMemo(() => {
    const sample = rows.slice(0, 40)
    return columns.map((name, i) => {
      const chars = Math.max(name.length + 2, ...sample.map(row => row[i]?.length ?? 4))
      return Math.min(360, Math.max(105, chars * 7.5 + 28))
    })
  }, [columns, rows])

  useEffect(() => {
    const el = view.current
    if (!el) return
    const update = () => {
      const next = visibleRows(rows.length, el.scrollTop, el.clientHeight)
      setRange(old => old.first === next.first && old.end === next.end ? old : next)
    }
    const observer = new ResizeObserver(update)
    observer.observe(el)
    el.addEventListener('scroll', update)
    update()
    return () => {
      observer.disconnect()
      el.removeEventListener('scroll', update)
    }
  }, [rows])

  function edit({ row, col }: Cell) {
    if (writable?.includes(columns[col])) {
      onEdit(changes.get(row * columns.length + col) ?? { row, col, value: rows[row][col] })
    }
  }

  function navigate(e: KeyboardEvent<HTMLDivElement>) {
    if (!rows.length) return
    let { row, col } = selection
    switch (e.key) {
      case 'Enter': case 'F2': e.preventDefault(); edit(selection); return
      case 'ArrowLeft': col--; break
      case 'ArrowRight': col++; break
      case 'ArrowUp': row--; break
      case 'ArrowDown': row++; break
      default: return
    }
    e.preventDefault()
    if (row < 0 || row >= rows.length || col < 0 || col >= columns.length) return
    select({ row, col })
    const el = e.currentTarget
    const top = row * rowHeight
    if (top < el.scrollTop) el.scrollTop = top
    if (top + 2 * rowHeight > el.scrollTop + el.clientHeight) el.scrollTop = top + 2 * rowHeight - el.clientHeight
    const header = el.querySelectorAll('th')[col + 1]
    if (header.offsetLeft < el.scrollLeft + 52) el.scrollLeft = header.offsetLeft - 52
    if (header.offsetLeft + header.offsetWidth > el.scrollLeft + el.clientWidth) {
      el.scrollLeft = header.offsetLeft + header.offsetWidth - el.clientWidth
    }
  }

  function spacer(count: number) {
    return count > 0 ? <tr aria-hidden="true"><td colSpan={columns.length + 1}
      style={{ height: count * rowHeight, padding: 0, border: 0 }} /></tr> : null
  }

  return <div ref={view} className="pg-grid-view" tabIndex={0} onKeyDown={navigate}>
    <table role="grid" aria-label="Query results" aria-rowcount={rows.length + 1}
      style={{ minWidth: widths.reduce((n, w) => n + w, 52) }}>
      <colgroup>
        <col style={{ width: 52 }} />
        {widths.map((width, i) => <col key={i} style={{ width }} />)}
      </colgroup>
      <thead><tr>
        <th>#</th>
        {columns.map((name, i) => <th key={i} title={name}>
          {editable?.primaryKey.includes(name) && <KeyRound size={12} aria-label="Primary key" />}
          {name}
        </th>)}
      </tr></thead>
      <tbody>
        {spacer(range.first)}
        {rows.slice(range.first, range.end).map((values, i) => {
          const row = range.first + i
          return <tr key={row} aria-rowindex={row + 2}>
            <td className="pg-grid-number">{row + 1}</td>
            {values.map((original, col) => {
              const draft = changes.get(row * columns.length + col)
              const value = draft ? draft.value : original
              return <td key={col} aria-selected={selection.row === row && selection.col === col}
                aria-readonly={!writable?.includes(columns[col])} data-draft={draft ? 'true' : undefined}
                title={value ?? 'NULL'} onClick={() => select({ row, col })} onDoubleClick={() => edit({ row, col })}>
                {value === null ? <i>NULL</i> : value}
              </td>
            })}
          </tr>
        })}
        {spacer(rows.length - range.end)}
      </tbody>
    </table>
    {rows.length === 0 && <div className="pg-grid-empty">No rows returned</div>}
  </div>
}

function Dialog({ title, children, onCancel, busy }: {
  title: string; children: ReactNode; onCancel: () => void; busy?: boolean
}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])
  return <dialog ref={ref} className="pg-grid-dialog" aria-label={title}
    onCancel={event => { event.preventDefault(); if (!busy) onCancel() }}>
    <h3>{title}</h3>
    {children}
  </dialog>
}

function CellEditor({ name, value, original, onStage, onCancel }: {
  name: string; value: string | null; original: string | null
  onStage: (next: string | null) => void; onCancel: () => void
}) {
  const [text, setText] = useState(value ?? '')
  const [isNull, setNull] = useState(value === null)
  const save = () => onStage(isNull ? null : text)
  return <Dialog title={`Edit ${name}`} onCancel={onCancel}>
    <textarea aria-label={name} placeholder={isNull ? 'NULL' : 'Enter a value'} spellCheck={false}
      onFocus={event => event.target.select()}
      value={isNull ? '' : text} onChange={event => { setNull(false); setText(event.target.value) }}
      onKeyDown={event => {
        if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
          event.preventDefault()
          save()
        }
      }} />
    <label><input type="checkbox" checked={isNull} onChange={e => setNull(e.target.checked)} /> Set to NULL</label>
    <div className="pg-grid-actions">
      {value !== original && <button onClick={() => onStage(original)}>Revert cell</button>}
      <button onClick={onCancel}>Cancel</button>
      <button className="pg-grid-primary" onClick={save}>Stage change</button>
    </div>
  </Dialog>
}

function Review({ table, edits, preview, onApply, onCancel, onSuccess }: Pick<Props, 'onApply'> & {
  table: Table; edits: Edit[]; preview: Promise<DraftPreview>; onCancel: () => void; onSuccess: () => void
}) {
  const [plan, setPlan] = useState<DraftPreview | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    let active = true
    preview.then(
      value => { if (active) setPlan(value) },
      err => { if (active) setError(String(err)) },
    )
    return () => { active = false }
  }, [preview])

  async function commit() {
    setBusy(true)
    try {
      await onApply(edits)
      onSuccess()
    } catch (err) {
      setError(String(err))
      setBusy(false)
    }
  }

  return <Dialog title="Draft Diff" onCancel={onCancel} busy={busy}>
    <p>{table.schema}.{table.name} · {edits.length} cell{edits.length === 1 ? '' : 's'} · One transaction</p>
    <div className="pg-grid-changes">
      {edits.map(({ column, original, value }, i) => <div key={i}>
        <strong>{column}</strong>
        <del>{original[column] === null ? 'NULL' : JSON.stringify(original[column])}</del>
        <ArrowRight size={13} />
        <ins>{value === null ? 'NULL' : JSON.stringify(value)}</ins>
      </div>)}
    </div>
    {plan?.requiredTransaction && <p className="draft-impact">
      {plan.rows.toLocaleString()} {plan.rows === 1 ? 'row' : 'rows'} targeted · Review the actual impact before committing.
    </p>}
    {plan ? <pre>{plan.sql}</pre> : !error && <p>Preparing SQL…</p>}
    {error && <div role="alert">{error}</div>}
    <div className="pg-grid-actions">
      <button disabled={busy} onClick={onCancel}>Back to drafts</button>
      <button className="pg-grid-primary" disabled={!plan?.sql || !!error || busy} onClick={commit}>
        <Check size={14} /> {plan?.requiredTransaction
          ? busy ? 'Running…' : 'Run in transaction'
          : busy ? 'Committing…' : 'Confirm & commit'}
      </button>
    </div>
  </Dialog>
}
