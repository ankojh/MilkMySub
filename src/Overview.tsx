import { useCallback, useEffect, useState, type ReactNode } from "react";
import { known, problemStatus, statusNames } from "./checked";
import type { ProviderIdV1 } from "./contracts";
import { localTime, source, Usage } from "./Usage";
import { signedIn, useSubscriptions, type Subscription } from "./useSubscriptions";

const names = { codex: "Codex", claude_code: "Claude Code", open_code: "OpenCode" };

function problemText(problem: Subscription["problem"]) {
  if (!problem) return null;
  if (problem === "not_saved") return "Couldn’t save this reading. Check local storage, then retry.";
  const reason = problem.provider;
  if (typeof reason === "object") return "Provider paused checks. Retry later.";
  if (reason === "account_changed") return "Account changed. Check the sign-in in Settings.";
  return statusNames[problemStatus(reason)] + ". Retry or check the account in Settings.";
}

function Card({ value, now, refresh, resets }: {
  resets: Map<string, string>;
  value: Subscription; now: number; refresh: (provider: ProviderIdV1) => Promise<void>;
}) {
  const { provider, snapshot, problem } = value;
  const name = names[provider];
  const key = "overview.hidden." + provider;
  const [hidden, setHidden] = useState(() => {
    try { return localStorage.getItem(key) === "yes"; } catch { return false; }
  });
  const [unsaved, setUnsaved] = useState(false);
  function toggle() {
    setHidden(!hidden);
    try {
      if (hidden) localStorage.removeItem(key);
      else localStorage.setItem(key, "yes");
      setUnsaved(false);
    } catch {
      setUnsaved(true);
    }
  }

  const [running, setRunning] = useState(0);
  const [failed, setFailed] = useState(false);
  const request = useCallback(async () => {
    setRunning(count => count + 1);
    setFailed(false);
    try { await refresh(provider); }
    catch { setFailed(true); }
    finally { setRunning(count => count - 1); }
  }, [provider, refresh]);
  const issue = failed ? "Refresh failed. Retry when the app is available." : problemText(problem);
  const pools = snapshot && known(snapshot.pools);
  const observed = snapshot && known(snapshot.observed_at);
  return <section className="subscription" aria-label={name}>
    <div className="line">
      <h2>{name}</h2>
      <button className="link" onClick={toggle} aria-label={(hidden ? "Show " : "Hide ") + name}>
        {hidden ? "Show" : "Hide"}
      </button>
    </div>
    {unsaved && <p role="alert">Visibility couldn’t be saved for next time.</p>}
    <div hidden={hidden}>
      <p role="status">{running ? "Refreshing…" : issue}</p>
      {!snapshot ? !issue && <p>Reading…</p> : !signedIn(value) ? <p>Signed out</p> : <>
        <div>Account {known(snapshot.label) || "not reported"} · Plan <b>{known(snapshot.plan) || "not reported"}</b></div>
        <small>{source(snapshot.source)} · {observed ? <>Updated <time dateTime={observed}>{localTime(observed)}</time></>
          : "Update time not reported"}</small>
        {!pools?.length && <p>Limits not reported.</p>}
        {pools?.map((pool, index) => {
          const meters = known(pool.meters);
          return <div key={pool.allowance}>
            <h3>Billing pool{pools.length > 1 && " " + (index + 1)}
              {pool.identity === "unresolved" && " · Identity unverified"}</h3>
            {!meters?.length && <p>Limits not reported.</p>}
            {meters?.map(meter => <Usage key={meter.id} meter={meter} now={now} refresh={request}
              passive={value.passive} resets={resets} />)}
          </div>;
        })}
        {provider === "claude_code" && <p>Limits update when Claude Code supplies a new reading through the optional status line helper. Set it up in Settings.</p>}
        {provider === "open_code" && <p>OpenCode lists configured providers only. It can’t confirm a Go subscription or report usage.</p>}
      </>}
      <div className="actions">
        <button aria-disabled={running > 0} onClick={() => !running && request()}>{issue ? "Retry" : "Refresh"}</button>
        <a href="#settings">Manage account →</a>
      </div>
    </div>
  </section>;
}

export function Overview({ empty, resets }: { empty: ReactNode; resets: Map<string, string> }) {
  const { subscriptions, refresh } = useSubscriptions();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    let timer: ReturnType<typeof setInterval> | undefined;
    function visibility() {
      clearInterval(timer);
      if (!document.hidden) {
        setNow(Date.now());
        timer = setInterval(() => setNow(Date.now()), 1000);
      }
    }
    visibility();
    document.addEventListener("visibilitychange", visibility);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, []);
  if (!subscriptions.length) return empty;
  return <>
    {subscriptions.map(value => <Card key={value.provider} value={value} now={now} refresh={refresh} resets={resets} />)}
    <p className="more">Automatic sending isn’t available yet.</p>
  </>;
}
