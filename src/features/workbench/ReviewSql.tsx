import { useEffect, useRef } from "react";
import { TriangleAlert } from "lucide-react";
import type { Profile, Warning } from "../../api/types";

export interface Review { sql: string; warnings: Warning[]; token: string }

export function ReviewSql({profile, review, close, confirm}: {
  profile: Profile; review: Review; close: () => void; confirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);
  return <dialog className="sql-review" ref={dialog} onCancel={close} aria-labelledby="review-title">
    <h2 id="review-title"><TriangleAlert size={19}/>Review high-risk SQL</h2>
    <div className="destination"><small className={profile.environment}>{profile.environment}</small>
      <strong>{profile.name}</strong> {profile.user}@{profile.host}:{profile.port}/{profile.database}</div>
    <ul>{review.warnings.map((warning,i) =>
      <li key={i}>{warning.code === "UNPARSED_SQL" ? "Batch" : "Statement "+warning.statement} · {warning.message}</li>
    )}</ul>
    <pre>{review.sql}</pre>
    <p>Running this batch can permanently change data. Check the database and all statements before continuing.</p>
    <footer>
      <button autoFocus onClick={close}>Cancel</button>
      <button className="danger" onClick={confirm}>Run on {profile.environment}</button>
    </footer>
  </dialog>;
}
