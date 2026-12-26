import { describe, expect, it } from 'vitest'
import { exportText, rowHeight, stage, toEdits, visibleRows } from './grid'

const data = {
  columns: ['id', 'note', 'tag'],
  rows: [['1', 'hello', null], ['2', 'world', '']],
}

describe('drafts', () => {
  it('coalesces repeated edits and removes changes when the original is restored', () => {
    const point = { row: 0, col: 2 }
    const first = stage(data, [], { ...point, value: '' })
    expect(first).toHaveLength(1)
    const next = stage(data, first, { ...point, value: 'new' })
    expect(next).toEqual([{ ...point, value: 'new' }])
    expect(stage(data, next, { ...point, value: null })).toEqual([])
  })

  it('preserves the full original row across edits and keeps SQL generation server-side', () => {
    const first = stage(data, [], { row: 0, col: 1, value: "O'Brien" })
    const next = stage(data, first, { row: 0, col: 2, value: '' })
    const original = { id: '1', note: 'hello', tag: null }
    expect(toEdits(data, next)).toEqual([
      { column: 'note', value: "O'Brien", original },
      { column: 'tag', value: '', original },
    ])
    expect(data.rows[0]).toEqual(['1', 'hello', null])
  })
})

describe('clipboard formats', () => {
  it('escapes CSV text and distinguishes NULL from an empty string', () => {
    const special = { columns: ['x,y', 'z'], rows: [['"ok"\r\na', null], ['', '1']] }
    expect(exportText(special, 'CSV')).toBe('"x,y",z\r\n"""ok""\r\na",\r\n"",1')
  })

  it('preserves duplicate labels and nulls in JSON', () => {
    const special = { columns: ['id', 'id', 'id_2', 'id'], rows: [['1', '2', null, '4']] }
    expect(JSON.parse(exportText(special, 'JSON'))).toEqual([
      { id: '1', id_3: '2', id_2: null, id_4: '4' },
    ])
  })
})

it('keeps the rendered slice bounded and covers both ends of a large result', () => {
  const n = 100_000
  const height = rowHeight * 10
  expect(visibleRows(n, 0, height)).toEqual({ first: 0, end: 16 })
  expect(visibleRows(n, rowHeight * 100, height)).toEqual({ first: 94, end: 116 })
  expect(visibleRows(n, rowHeight * n - height, height)).toEqual({ first: n - 16, end: n })
  expect(visibleRows(n, -500, height)).toEqual({ first: 0, end: 16 })
  expect(visibleRows(3, 5000, height)).toEqual({ first: 0, end: 3 })
  expect(visibleRows(0, 0, height)).toEqual({ first: 0, end: 0 })
})
