import { useEffect, useRef, useState } from "react";
import { CheckCircle2, CircleAlert, Database, LoaderCircle, Plug, Trash2, X } from "lucide-react";
import { defaultThresholds, type Environment, type Profile } from "../../api/types";
import "./connections.css";

interface Props {
  initial: Profile | null;
  onClose: () => void;
  onSave: (profile: Profile, password: string | null) => Promise<void>;
  onTest: (profile: Profile, password: string | null) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
}

const defaults: Profile = {
  id: "", name: "", group: "", environment: "Local",
  host: "localhost", port: 5432, database: "postgres", user: "postgres",
  tls: false, guard: true, readOnly: false, hasPassword: false, thresholds: defaultThresholds,
};
const environments: Environment[] = ["Local", "Staging", "Prod"];
type Action = "test" | "save" | "delete";

function localHost(host: string) {
  return /^(localhost|127(?:\.\d{1,3}){3}|::1|\[::1\])$/i.test(host.trim());
}

export function ConnectionDialog({ initial, onClose, onSave, onTest, onDelete }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const [profile, setProfile] = useState<Profile>(() => initial?.environment === "Prod"
    ? { ...initial, guard: true, readOnly: true } : initial ?? defaults);
  const [secret, setSecret] = useState("");
  const [clear, setClear] = useState(false);
  const [manualTls, setManualTls] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState<Action | null>(null);
  const [error, setError] = useState("");
  const [tested, setTested] = useState(false);

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    form.current?.querySelector("input")?.focus();
    return () => el.close();
  }, []);

  const prod = profile.environment === "Prod";
  const host = profile.host.trim();
  const defaultName = `${profile.database}@${host}`;
  const targetChanged = initial && (host !== initial.host || profile.port !== initial.port ||
    profile.database !== initial.database || profile.user !== initial.user || profile.tls !== initial.tls);
  const limits = profile.thresholds ?? defaultThresholds;
  const invalidLimits = limits.notice > limits.confirm || limits.confirm > limits.transaction;
  const needsPassword = !!(initial?.hasPassword && targetChanged && !secret && !clear);

  function clearStatus() {
    setTested(false);
    setError("");
  }

  function change(patch: Partial<Profile>) {
    setProfile(current => ({ ...current, ...patch }));
    clearStatus();
  }

  function selectEnvironment(environment: Environment) {
    if (environment === "Prod") {
      change({ environment, guard: true, readOnly: true, tls: true });
      setManualTls(false);
    } else {
      change({ environment, ...(!manualTls && !initial && { tls: !localHost(host) }) });
    }
  }

  function confirmDelete(show: boolean) {
    clearStatus();
    setDeleting(show);
  }

  function close() {
    if (busy) return;
    if (deleting) confirmDelete(false);
    else onClose();
  }

  async function run(action: Action) {
    if (busy) return;
    if (action !== "delete" && (needsPassword || invalidLimits || !form.current?.reportValidity())) return;
    setBusy(action);
    clearStatus();
    try {
      const data = { ...profile, host, group: profile.group.trim(), name: profile.name.trim() || defaultName };
      const password = clear ? "" : secret || null;
      if (action === "test") {
        await onTest(data, password);
        setTested(true);
      } else {
        if (action === "delete") await onDelete(initial!.id);
        else await onSave(data, password);
        onClose();
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  }

  return <dialog ref={dialog} className="connection-dialog" aria-labelledby="connection-title"
    onCancel={event => { event.preventDefault(); close(); }}>
    <div className="connection-heading">
      {deleting ? <Trash2 size={19} /> : <Database size={19} />}
      <h2 id="connection-title">{deleting ? "Delete connection?" : initial ? "Edit connection" : "New connection"}</h2>
      <button type="button" aria-label="Close" disabled={!!busy} onClick={close}><X size={17} /></button>
    </div>
    {deleting && initial ?
      <p className="connection-delete-copy">Remove <strong>{initial.name}</strong>, its saved credentials and its query history from this device?
        Your PostgreSQL database will stay intact.</p> :
      <form ref={form} id="connection-form" autoComplete="off" spellCheck={false}
        onSubmit={event => { event.preventDefault(); void run("save"); }}>
        <fieldset className="connection-fields" disabled={!!busy}>
          <div className="connection-pair">
            <label>Name
              <input value={profile.name} placeholder={defaultName} onChange={e => change({ name: e.target.value })} />
            </label>
            <label>Group
              <input value={profile.group} placeholder="Optional" onChange={e => change({ group: e.target.value })} />
            </label>
          </div>
          <fieldset className="connection-env">
            <legend>Environment</legend>
            <div>
              {environments.map(environment => <label key={environment} data-env={environment}>
                <input type="radio" name="environment" value={environment}
                  checked={profile.environment === environment} onChange={() => selectEnvironment(environment)} />
                <span>{environment}</span>
              </label>)}
            </div>
          </fieldset>
          <div className="connection-pair connection-target">
            <label>Host
              <input required pattern=".*\S.*" value={profile.host} onChange={e => {
                const host = e.target.value;
                change({ host, ...(!manualTls && !prod && { tls: !localHost(host) }) });
              }} />
            </label>
            <label>Port
              <input type="number" required min="1" max="65535" value={profile.port || ""}
                onChange={e => change({ port: Number(e.target.value) })} />
            </label>
          </div>
          <div className="connection-pair">
            <label>Database
              <input required value={profile.database} onChange={e => change({ database: e.target.value })} />
            </label>
            <label>User
              <input required value={profile.user} onChange={e => change({ user: e.target.value })} />
            </label>
          </div>
          <div className="connection-password">
            <div>
              <label htmlFor="pg-password">Password</label>
              {initial?.hasPassword && <label className="connection-option">
                <input type="checkbox" checked={clear} onChange={event => {
                  setClear(event.target.checked);
                  setSecret("");
                  clearStatus();
                }} /> Clear saved password
              </label>}
            </div>
            <input id="pg-password" type="password" autoComplete="new-password" value={secret} disabled={clear}
              placeholder={clear ? "No password" : needsPassword ? "Re-enter password" :
                initial?.hasPassword ? "Leave blank to keep saved password" : "Optional"}
              onChange={e => { setSecret(e.target.value); clearStatus(); }} />
            {needsPassword && <small role="alert">The connection target changed. Re-enter the password or clear the saved one.</small>}
          </div>
          <div className="connection-options">
            <label className="connection-option">
              <input type="checkbox" checked={profile.tls}
                onChange={e => { setManualTls(true); change({ tls: e.target.checked }); }} /> Require TLS
            </label>
            <label className="connection-option">
              <input type="checkbox" checked={profile.guard} disabled={prod}
                onChange={e => change({ guard: e.target.checked })} /> SQL guard
            </label>
            <label className="connection-option">
              <input type="checkbox" checked={profile.readOnly} disabled={prod}
                onChange={e => change({ readOnly: e.target.checked })} /> Read-only
            </label>
          </div>
          {prod && <small>Prod stays read-only until you unlock writes in the workbench. Each write requires transaction review.</small>}
          <fieldset className="connection-limits">
            <legend>SQL guard · Row thresholds</legend>
            <div className="connection-pair">
              {([["notice", "Notify above"], ["confirm", "Confirm above"], ["transaction", "Transaction above"]] as const)
                .map(([key, title]) => <label key={key}>{title}
                  <input type="number" required min={0} max={1_000_000_000} step={1}
                    value={Number.isNaN(limits[key]) ? "" : limits[key]}
                    onChange={e => change({ thresholds: { ...limits, [key]: e.target.valueAsNumber } })} />
                </label>)}
            </div>
            {invalidLimits ? <small role="alert">Use ascending thresholds. Equal values are allowed.</small>
              : !profile.guard && <small>Enable SQL guard to apply these thresholds.</small>}
          </fieldset>
          {!profile.tls && !localHost(host) && <small role="alert">TLS is off. Traffic to this host will be unencrypted.</small>}
          {initial && (targetChanged || profile.environment !== initial.environment) &&
            <small role="alert">Changing the target or environment clears this connection’s query history on save.</small>}
        </fieldset>
      </form>}
    {error && <div className="connection-status" role="alert"><CircleAlert size={15} /> {error}</div>}
    {tested && <div className="connection-status" role="status"><CheckCircle2 size={15} /> Connection successful</div>}
    <div className="connection-actions">
      {initial && !deleting && <button className="connection-remove" disabled={!!busy}
        onClick={() => confirmDelete(true)}><Trash2 size={14} /> Delete</button>}
      {!deleting && <button disabled={!!busy || needsPassword} onClick={() => run("test")}>
        {busy === "test" ? <LoaderCircle size={14} /> : <Plug size={14} />} {busy === "test" ? "Testing…" : "Test"}
      </button>}
      <button disabled={!!busy} onClick={close}>Cancel</button>
      {deleting ? <button className="connection-danger" disabled={!!busy} onClick={() => run("delete")}>
        {busy === "delete" ? "Deleting…" : "Delete connection"}
      </button> :
      <button className="connection-primary" type="submit" form="connection-form" disabled={!!busy || needsPassword}>
        {busy === "save" ? "Saving…" : "Save connection"}
      </button>}
    </div>
  </dialog>;
}
