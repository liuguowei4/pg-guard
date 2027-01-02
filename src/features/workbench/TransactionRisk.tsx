import { useEffect, useState } from "react";
import { Activity, TriangleAlert } from "lucide-react";
import { api } from "../../api/client";
import type { TransactionRisk } from "../../api/types";

// null = checking, undefined = unavailable. Neither is evidence of no waits.
type Sample = TransactionRisk | null | undefined;

export function useTransactionRisk(id: string, token: string, enabled: boolean) {
  const [sample, setSample] = useState<Sample>(null);
  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let inFlight = false;
    let timer: number | undefined;
    let revision = 0;

    async function observe() {
      if (disposed || inFlight || document.hidden) return;
      const current = revision;
      inFlight = true;
      try {
        const response = await api.transactionRisk(id, token);
        if (!disposed && current === revision) setSample(response);
      } catch {
        // A monitoring failure must never prevent a rollback or change the deadline.
        if (!disposed && current === revision) setSample(undefined);
      } finally {
        inFlight = false;
        if (!disposed && !document.hidden) {
          timer = window.setTimeout(observe, current === revision ? 5000 : 0);
        }
      }
    }
    function visibility() {
      revision++;
      window.clearTimeout(timer);
      setSample(null);
      if (!document.hidden) void observe();
    }
    document.addEventListener("visibilitychange", visibility);
    // StrictMode may re-mount a review before the first observation starts.
    void Promise.resolve().then(observe);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [id, token, enabled]);
  return sample;
}

export function RiskNotice({sample, onInspect}: {
  sample: Sample;
  onInspect?: (pid: number) => void;
}) {
  const count = sample?.blockedPids.length ?? 0;
  const long = sample?.transactionMs != null && sample.transactionMs >= 60_000;
  const warning = count > 0 || long || sample?.limited || sample === undefined;
  const label = sample === null ? "Checking lock waits…" :
    !sample ? "Lock status unavailable" :
    count ? "Blocking " + (sample.limited ? "at least " : "") + count + (count === 1 ? " session" : " sessions") :
    sample.limited ? "Lock status unknown · Limited visibility" : "No direct lock waits observed";
  return <div className={"tx-risk" + (count ? " blocking" : warning ? " caution" : "")}>
    {warning ? <TriangleAlert size={14}/> : <Activity size={14}/>}
    <strong role="status" title={count ? "Waiting PIDs · " + sample?.blockedPids.join(", ") : undefined}>{label}</strong>
    {sample && <span>PID {sample.pid}{sample.transactionMs != null &&
      " · " + (long ? "Long transaction " : "Open ") + Math.floor(sample.transactionMs / 1000) + "s"}</span>}
    {sample && onInspect && <button onClick={() => onInspect(sample.pid)} aria-haspopup="dialog">
      {count ? "View blocked sessions" : "View session"}
    </button>}
  </div>;
}
