import { Fragment, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import { Activity, ArrowRight, Clock3, GitFork, LockKeyhole, RefreshCw, Search, X } from "lucide-react";
import { api } from "../../api/client";
import type { ActivitySession, ActivitySnapshot, Profile } from "../../api/types";
import { elapsed, indexSessions, lockPaths, long, slow, waiting, type SessionIndex } from "./sessions";
import "./activity.css";

interface ActivityProps {
  profile: Profile;
  onClose: () => void;
  focusPid?: number;
  review?: boolean;
}

function useActivity(id: string) {
  const [snapshot, setSnapshot] = useState<ActivitySnapshot>();
  const [updated, setUpdated] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(true);
  const [auto, setAuto] = useState(false);
  const [sql, setSql] = useState(false);
  const [revision, refresh] = useReducer(n => n + 1, 0);
  const flight = useRef<Promise<void>>(undefined);

  useEffect(() => {
    let closed = false;
    async function read() {
      // A privacy toggle can supersede a request in flight. Let it finish
      // without displaying its result or starting another connection alongside it.
      await flight.current;
      if (closed) return;
      try {
        const next = await api.activity(id, sql);
        if (!closed) {
          setSnapshot(next);
          setUpdated(new Date().toLocaleTimeString());
          setError("");
        }
      } catch (err) {
        if (!closed) setError(String(err) || "Activity unavailable.");
      } finally {
        if (!closed) setBusy(false);
      }
    }
    setBusy(true);
    flight.current = read();
    return () => { closed = true; };
  }, [id, sql, revision]);

  useEffect(() => {
    if (!auto || busy) return;
    let timer: number | undefined;
    const schedule = () => {
      window.clearTimeout(timer);
      if (!document.hidden) timer = window.setTimeout(refresh, 5000);
    };
    schedule();
    document.addEventListener("visibilitychange", schedule);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
    };
  }, [auto, busy, revision]);

  function toggleSql() {
    setSnapshot(undefined);
    setUpdated("");
    setError("");
    setSql(!sql);
  }
  return { snapshot, updated, error, busy, auto, setAuto, sql, toggleSql, refresh };
}

function SessionDetail({ row, index, showSql, select, partial }: {
  row: ActivitySession; index: SessionIndex; showSql: boolean; select: (pid: number) => void; partial: boolean;
}) {
  const { paths, clipped } = lockPaths(row.pid, index);
  const count = index.waiters.get(row.pid)?.length;
  return <section className="activity-detail" aria-label="Session details" key={row.pid}>
    <div className="activity-detail-title">
      <strong>PID {row.pid}</strong>
      <span>{row.user || "Unknown user"} · {row.application || "Unknown application"}</span>
      {!!count && <b>Directly blocking {partial && "at least "}{count}</b>}
    </div>
    <div className="activity-relations">
      <strong><GitFork size={14}/>Lock chain</strong>
      {!!paths.length && <span>Waiter → blocker</span>}
      {!paths.length && <span>{partial ? "No visible dependencies in this partial snapshot." : "No lock dependencies observed."}</span>}
    </div>
    {paths.map(({ pids, note }, line) => <div className="activity-chain" key={line}>
      {pids.map((pid, i) => {
        const session = index.sessions.get(pid);
        return <Fragment key={i}>
          {i > 0 && <ArrowRight size={14}/>}
          {session && pid !== row.pid
            ? <button onClick={() => select(pid)} title={session.user || undefined}>PID {pid}</button>
            : <code aria-current={pid === row.pid || undefined}>PID {pid}</code>}
        </Fragment>;
      })}
      {note && <small>{note}</small>}
    </div>)}
    {clipped && <p>More paths exist. Select another PID to explore.</p>}
    {showSql && <>
      <strong>{row.state === "active" ? "Current SQL" : "Last SQL"} · up to 1,024 characters</strong>
      {row.sql ? <pre>{row.sql}</pre> : <p>SQL unavailable for this session.</p>}
    </>}
  </section>;
}

const filters = ["Sessions", "Active", "Lock waits", "Blockers", "Slow ≥ 3s", "In transaction ≥ 60s"] as const;
type Filter = typeof filters[number];
function matches(row: ActivitySession, filter: Filter, index: SessionIndex) {
  switch (filter) {
    case "Sessions": return true;
    case "Active": return row.state === "active";
    case "Lock waits": return waiting(row);
    case "Blockers": return index.waiters.has(row.pid);
    case "Slow ≥ 3s": return slow(row);
    case "In transaction ≥ 60s": return long(row);
  }
}

export function ActivityDialog(props: ActivityProps) {
  // Reset the snapshot, filters, selection and SQL opt-in on a target change.
  return <ActivityView key={props.profile.id} {...props}/>;
}

function ActivityView({ profile, onClose, focusPid, review }: ActivityProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const selected = useRef<HTMLTableRowElement>(null);
  const [pid, setPid] = useState(focusPid);
  const [filter, setFilter] = useState<Filter>("Sessions");
  const [search, setSearch] = useState("");
  const { snapshot, updated, busy, error, auto, setAuto, sql, toggleSql, refresh } = useActivity(profile.id);
  const index = useMemo(() => indexSessions(snapshot?.sessions ?? []), [snapshot]);
  const rows = snapshot?.sessions ?? [];
  const query = search.trim().toLowerCase();
  const visible = rows.filter(row => matches(row, filter, index) && (!query ||
    [row.pid, row.user, row.application, row.state, row.waitType, row.waitEvent].join(" ").toLowerCase().includes(query)));
  const selection = pid === undefined ? visible[0] : visible.find(row => row.pid === pid);
  const partial = !!(snapshot?.truncated || snapshot?.limited);

  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);
  useEffect(() => {
    selected.current?.scrollIntoView?.({ block: "nearest" });
  }, [selection?.pid]);

  function selectRelated(next: number) {
    setFilter("Sessions");
    setSearch("");
    setPid(next);
  }

  return <dialog className="activity-dialog" ref={dialog} aria-labelledby="activity-title"
    onCancel={e => { e.preventDefault(); onClose(); }}>
    <header>
      <Activity size={19}/>
      <h2 id="activity-title">Database activity</h2>
      <small className={profile.environment}>{profile.environment}</small>
      <span title={profile.name + " · " + profile.database}>{profile.name} · {profile.database}</span>
      <label><input type="checkbox" checked={auto} onChange={e => setAuto(e.target.checked)}/>Auto-refresh · 5s</label>
      <button className="activity-refresh" onClick={refresh} disabled={busy}>
        <RefreshCw size={14} className={busy ? "spin" : ""}/>{error ? "Retry" : "Refresh"}
      </button>
      <button aria-label="Close activity" onClick={onClose}><X size={17}/></button>
    </header>
    {review && <div className="activity-banner">
      <Clock3 size={14}/>Your transaction is still pending. The rollback countdown continues.
      <button onClick={onClose}>Back to review</button>
    </div>}
    {error && <div role="alert" className="activity-failure">
      {snapshot ? "Refresh failed. Showing an older snapshot. " : "Could not load activity. "}{error}
    </div>}
    <div className="activity-filters" role="group" aria-label="Filter by activity">
      {filters.map(name => {
        const count = rows.filter(row => matches(row, name, index)).length;
        const incomplete = snapshot?.truncated || (name !== "Sessions" && snapshot?.limited);
        const value = incomplete ? (count ? "≥ " + count : "—") : count;
        return <button key={name} aria-pressed={name === filter} disabled={!snapshot}
          onClick={() => { setFilter(name); setPid(undefined); }}>
          {name} <b>{snapshot ? value : "—"}</b>
        </button>;
      })}
    </div>
    <div className="activity-tools">
      <label className="filter">
        <Search size={14}/>
        <input type="search" value={search} spellCheck={false} aria-label="Filter sessions"
          placeholder="PID, user, application, state or wait event"
          onChange={e => { setSearch(e.target.value); setPid(undefined); }}/>
      </label>
      <label title="Query text may contain sensitive values. Visible only in this dialog.">
        <input type="checkbox" checked={sql} onChange={toggleSql}/>Show SQL snippets
      </label>
      <span role="status">{busy ? "Refreshing…" : updated && (error ? "Last success " : "Updated ") + updated}</span>
    </div>
    {partial && <div className="activity-banner">
      {snapshot?.truncated && "Session limit reached. "}
      {snapshot?.limited && "Some session or lock details are unavailable. "}
      Counts and chains may be incomplete.
    </div>}
    <div className="activity-list" aria-busy={busy}>
      {!!visible.length && <table aria-label="Database sessions">
        <thead><tr><th>PID</th><th>User</th><th>Application</th><th>State</th>
          <th title="Active query duration">Query</th><th title="Open transaction duration">Transaction</th>
          <th>Wait event</th><th>Blocked by</th></tr></thead>
        <tbody>{visible.map(row => {
          const current = selection === row;
          const wait = [row.waitType, row.waitEvent].filter(Boolean).join(" / ");
          const affected = index.waiters.get(row.pid)?.length;
          const blockedBy = row.blockers.map(id => id === 0 ? "Prepared" : id).join(", ");
          return <tr key={row.pid} aria-current={current || undefined} ref={current ? selected : null}
            onClick={() => setPid(row.pid)}>
            <th scope="row"><button aria-label={"Inspect PID " + row.pid} aria-pressed={current}>{row.pid}</button></th>
            <td title={row.user ?? undefined}>{row.user || "—"}</td>
            <td title={row.application ?? undefined}>{row.application || "—"}</td>
            <td title={row.state ?? undefined}>
              {!!affected && <LockKeyhole size={12} aria-label={"Blocking " + affected}/>}
              <span className={row.state === "active" ? "active" : ""}>{row.state ?? "Restricted"}</span>
            </td>
            <td className={slow(row) ? "slow" : ""}>{elapsed(row.queryMs)}</td>
            <td className={long(row) ? "slow" : ""}>{elapsed(row.transactionMs)}</td>
            <td title={wait} className={waiting(row) ? "waiting" : ""}>{wait || "—"}</td>
            <td className="waiting" title={blockedBy}>{blockedBy || (waiting(row) ? "Unknown" : "")}</td>
          </tr>;
        })}</tbody>
      </table>}
      {!visible.length && <p>{!snapshot ? (busy ? "Loading sessions…" : "No snapshot available.") :
        (rows.length ? "No matching sessions" : "No other sessions observed in this database.")}</p>}
    </div>
    {selection && <SessionDetail row={selection} index={index} partial={partial} showSql={sql} select={selectRelated}/>}
    {snapshot && pid !== undefined && !selection && <div className="activity-banner">
      PID {pid} is outside the current view.
      <button onClick={() => setPid(undefined)}>Clear selection</button>
    </div>}
    <footer><LockKeyhole size={12}/>Read-only · Current database only
      <span>{snapshot && visible.length + " of " + rows.length + " sessions shown"}</span>
    </footer>
  </dialog>;
}
