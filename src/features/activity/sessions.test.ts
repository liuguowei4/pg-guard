import { expect, it } from "vitest";
import type { ActivitySession } from "../../api/types";
import { elapsed, indexSessions, lockPaths, long, slow, waiting } from "./sessions";

function session(pid: number, ...blockers: number[]): ActivitySession {
  return {
    pid, blockers, application: "demo", user: "tester", state: "active", sql: null,
    queryMs: 3000, transactionMs: 60000, waitEvent: null, waitType: null,
  };
}

it("traces towards both blockers and waiters without reversing the arrow", () => {
  const graph = indexSessions([session(1), session(2, 1), session(3, 2), session(4, 2, 1)]);
  expect(lockPaths(1, graph).paths.map(p => p.pids)).toEqual([[3, 2, 1], [4, 2, 1], [4, 1]]);
  expect(lockPaths(3, graph).paths.map(p => p.pids)).toEqual([[3, 2, 1]]);
  expect(lockPaths(2, graph).paths.map(p => p.pids)).toEqual([[2, 1], [3, 2], [4, 2]]);
});

it("distinguishes unavailable blockers, prepared transactions and cycles", () => {
  const graph = indexSessions([
    session(10, 88, 0), session(11, 12), session(12, 11), { ...session(13), waitType: "Lock" },
  ]);
  expect(lockPaths(10, graph).paths).toEqual([
    { pids: [10, 88], note: "Outside snapshot" },
    { pids: [10, 0], note: "Prepared transaction" },
  ]);
  expect(lockPaths(11, graph).paths[0]).toEqual({ pids: [11, 12, 11], note: "Cycle detected" });
  expect(lockPaths(13, graph).paths[0].note).toBe("Blocker unavailable");
});

it("bounds chain length and fan-out in large graphs", () => {
  const graph = indexSessions(Array.from({ length: 30 }, (_, i) => session(i + 1, i + 2, i + 3)));
  const result = lockPaths(1, graph);
  expect(result.clipped).toBe(true);
  expect(result.paths).toHaveLength(16);
  expect(result.paths.every(path => path.pids.length === 8 && path.note === "More levels")).toBe(true);
});

it("classifies at the thresholds, avoiding stale idle queries and non-lock waits", () => {
  const row = session(2);
  expect(slow(row)).toBe(true);
  expect(slow({ ...row, queryMs: 2999 })).toBe(false);
  expect(slow({ ...row, state: "idle in transaction" })).toBe(false);
  expect(long(row)).toBe(true);
  expect(long({ ...row, transactionMs: null })).toBe(false);
  expect(waiting({ ...row, waitType: "Client" })).toBe(false);
  expect(waiting({ ...row, waitType: "Lock" })).toBe(true);
  expect(elapsed(null)).toBe("—");
  expect(elapsed(2999)).toBe("2.9s");
  expect(elapsed(60500)).toBe("1m 0s");
  expect(elapsed(3699000)).toBe("1h 1m");
});
