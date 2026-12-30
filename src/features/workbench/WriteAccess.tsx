import { useCallback, useEffect, useRef, useState } from "react";
import { LockKeyhole, UnlockKeyhole } from "lucide-react";
import { api } from "../../api/client";
import type { GrantMinutes, Profile, WriteGrant } from "../../api/types";
import { ReviewDialog } from "./ReviewSql";

// A grant belongs to this open workbench, never to the saved connection or
// SQL buffer. Only Rust decides whether a write or commit is authorized.
export function useWriteAccess(id: string) {
  const [grant, setGrant] = useState<WriteGrant | null>(null);
  const [error, setError] = useState("");
  const active = useRef<string | null>(null);
  const deadline = useRef(0);
  const generation = useRef(0);

  const clear = useCallback(() => {
    ++generation.current;
    active.current = null;
    setGrant(null);
  }, []);

  const lock = useCallback(async () => {
    const token = active.current;
    clear();
    if (!token) return;
    const request = generation.current;
    try { await api.lockWrites(id, token); }
    catch (err) {
      if (request === generation.current) setError("Could not confirm the write lock. " + String(err));
    }
  }, [id, clear]);

  useEffect(() => {
    const leave = () => { void lock(); };
    window.addEventListener("pagehide", leave);
    return () => { window.removeEventListener("pagehide", leave); leave(); };
  }, [lock]);

  async function unlock(minutes: GrantMinutes) {
    const request = ++generation.current;
    const started = Date.now();
    const result = await api.unlockWrites(id, minutes);
    if (request !== generation.current) {
      await api.lockWrites(id, result.token);
      return;
    }
    active.current = result.token;
    deadline.current = started + result.remainingMs;
    setError("");
    setGrant(result);
  }

  const sync = useCallback(async () => {
    const token = active.current;
    if (!token) return;
    const request = ++generation.current;
    const started = Date.now();
    try {
      const left = await api.writeStatus(id, token);
      if (request !== generation.current) return;
      if (left <= 0) return clear();
      deadline.current = started + left;
      setGrant(current => current && { ...current, remainingMs: left });
    } catch (err) {
      if (request !== generation.current) return;
      setError("Write access could not be verified. " + String(err));
      void lock();
    }
  }, [id, clear, lock]);

  useEffect(() => {
    if (!grant?.token) return;
    let ticks = 0;
    const timer = window.setInterval(() => {
      const left = deadline.current - Date.now();
      setGrant(current => current && { ...current, remainingMs: Math.max(0, left) });
      if (left <= 0 || ++ticks % 5 === 0) void sync();
    }, 1000);
    const refocus = () => { void sync(); };
    window.addEventListener("focus", refocus);
    return () => { clearInterval(timer); window.removeEventListener("focus", refocus); };
  }, [grant?.token, sync]);

  return { grant, unlock, lock, sync, clear, error };
}

const durations = [[0, "One batch"], [5, "5 min"], [15, "15 min"], [30, "30 min"]] as const;

export function WriteAccess({profile, access, disabled}: {
  profile: Profile; access: ReturnType<typeof useWriteAccess>; disabled: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [minutes, setMinutes] = useState<GrantMinutes>(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function enable() {
    setBusy(true);
    try {
      await access.unlock(minutes);
      setOpen(false);
    } catch (err) { setError(String(err)); }
    finally { setBusy(false); }
  }

  if (access.grant) {
    const seconds = Math.ceil(access.grant.remainingMs / 1000);
    return <button className="writable temporary-writes" disabled={disabled}
      onClick={() => void access.lock()} title="Lock Prod now and return to read-only mode">
      <UnlockKeyhole size={14}/>{access.grant.once ? "One batch" : "Writes"}
      {" "}{Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, "0")} · Lock now
    </button>;
  }

  return <>
    <button className="readonly" disabled={disabled} onClick={() => {
      setMinutes(0); setError(""); setOpen(true);
    }} title="Unlock temporary writes on this Prod connection">
      <LockKeyhole size={14}/>Read-only · Unlock
    </button>
    {open && <ReviewDialog title="Unlock temporary writes?" profile={profile} close={() => !busy && setOpen(false)}>
      <fieldset className="access-options" disabled={busy}>
        <legend>Write access for this Prod connection</legend>
        {durations.map(([value, title]) => <label key={value}>
          <input type="radio" name="duration" checked={minutes === value} onChange={() => setMinutes(value)}/>
          {title}
        </label>)}
      </fieldset>
      <p>{minutes ? "Writes expire after " + minutes + " minutes." : "Run one write batch within 5 minutes."}
        {" "}Switching connections ends access. Any pending transaction rolls back when access expires.</p>
      <p>SQL guard stays on. Review writes in a transaction before committing, including Draft Diff changes.</p>
      {error && <div role="alert">{error}</div>}
      <footer>
        <button autoFocus disabled={busy} onClick={() => setOpen(false)}>Cancel</button>
        <button className="danger" disabled={busy} onClick={enable}>
          <UnlockKeyhole size={15}/>{busy ? "Unlocking…" : "Unlock writes"}
        </button>
      </footer>
    </ReviewDialog>}
  </>;
}
