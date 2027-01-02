import type { ActivitySession } from "../../api/types";

export function elapsed(ms: number | null) {
  if (ms === null) return "—";
  if (ms < 1000) return ms + " ms";
  if (ms < 60_000) return (Math.floor(ms / 100) / 10).toFixed(1) + "s";
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 60) return minutes + "m " + (Math.floor(ms / 1000) % 60) + "s";
  return Math.floor(minutes / 60) + "h " + (minutes % 60) + "m";
}

export const slow = (s: ActivitySession) => s.state === "active" && (s.queryMs ?? 0) >= 3000;
export const long = (s: ActivitySession) => (s.transactionMs ?? 0) >= 60_000;
export const waiting = (s: ActivitySession) => s.waitType === "Lock" || s.blockers.length > 0;

export function indexSessions(rows: ActivitySession[]) {
  const sessions = new Map(rows.map(row => [row.pid, row]));
  const waiters = new Map<number, number[]>();
  for (const row of rows) {
    for (const blocker of row.blockers) {
      const list = waiters.get(blocker) ?? [];
      list.push(row.pid);
      waiters.set(blocker, list);
    }
  }
  return { sessions, waiters };
}

export type SessionIndex = ReturnType<typeof indexSessions>;

// A visible row can be both a waiter and a blocker. Follow both directions
// independently, always rendering paths in waiter → blocker order.
export function lockPaths(pid: number, { sessions, waiters }: SessionIndex) {
  const paths: { pids: number[]; note?: string }[] = [];
  let clipped = false;
  function walk(path: number[], upstream: boolean) {
    const last = path[path.length - 1];
    const row = sessions.get(last);
    const next = upstream ? row?.blockers : waiters.get(last);
    const cycle = path.indexOf(last) < path.length - 1;
    if (!cycle && next?.length && path.length < 8) {
      for (const id of next) {
        if (paths.length === 16) { clipped = true; break; }
        walk([...path, id], upstream);
      }
      return;
    }
    let note: string | undefined;
    if (cycle) note = "Cycle detected";
    else if (next?.length) note = "More levels";
    else if (last === 0) note = "Prepared transaction";
    else if (!row) note = "Outside snapshot";
    else if (upstream && row.waitType === "Lock") note = "Blocker unavailable";
    if (path.length > 1 || note) paths.push({ pids: upstream ? path : path.reverse(), note });
  }
  walk([pid], true);
  walk([pid], false);
  return { paths, clipped };
}
