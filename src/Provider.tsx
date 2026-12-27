import { useEffect, useRef, useState, type ReactNode } from "react";
import { statusNames, Time, type Status } from "./checked";
import type { ProviderIdV1 } from "./contracts";
import { disconnect, onFocus, openInstallPage, pausedUntil } from "./desktop";
import { Installations } from "./Installations";
import { tags } from "./names";

/** False when the user disconnected the provider, null before the first check. */
export type Connected = { connected: boolean | null };

/** The one button that leads on, when the text alone doesn’t. */
const pages: Partial<Record<Status, "own" | "node">> = {
  missing: "own", broken: "own", incompatible: "own", node_missing: "node",
};

function InstallPage({ page, label }: { page: ProviderIdV1 | "node"; label: string }) {
  const [address, setAddress] = useState<string | null>(null);
  return <>
    <button type="button" className="quiet" onClick={() => void openInstallPage(page).then(setAddress)}>{label}</button>
    {address !== null && <p role="alert">Your browser didn’t open. {address && <>Go to <code>{address}</code></>}</p>}
  </>;
}

/**
 * One provider: where it stands, what was read, and the next step. It checks by itself unless the
 * user disconnected it. `after` follows the result and can ask for a new check.
 */
export function Provider<T extends { answer: object }>(props: Connected & {
  id: ProviderIdV1;
  name: string;
  about: string;
  check: () => Promise<T>;
  status: (result: T) => Status;
  children: (result: T) => ReactNode;
  after?: (result: T, again: () => void) => ReactNode;
  disconnected?: ReactNode;
}) {
  const { id, name, about, check, status, children, after, disconnected } = props;
  const [connected, setConnected] = useState(props.connected);
  const [result, setResult] = useState<T | null>(null);
  const [failure, setFailure] = useState<{ until: string | null } | null>(null);
  /** The user waits for this check. A quiet one leaves the last result as it is. */
  const [busy, setBusy] = useState(false);
  const [unsaved, setUnsaved] = useState<string | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  /** Counts the checks, so that only the newest one is shown. */
  const run = useRef({ number: 0, running: false, stopping: false });

  const now: Status | null = result ? status(result) : failure ? (failure.until ? "busy" : "failed") : null;

  function start(quiet: boolean) {
    const current = run.current;
    if (current.stopping) return;
    if (!quiet) setBusy(true);
    const number = ++current.number;
    current.running = true;
    const end = (result: T | null, failure: { until: string | null } | null) => {
      if (number !== current.number) return;
      current.running = false;
      setBusy(false);
      setResult(result);
      setFailure(failure);
      if (result && "read" in result.answer) setConnected(true);
    };
    check().then(result => end(result, null), error => end(null, { until: pausedUntil(error) }));
  }
  function press() {
    // A check that runs already gives the same answer.
    if (run.current.running) return setBusy(true);
    setUnsaved(null);
    if (connected === false) setConnected(null);
    start(false);
  }
  function again() {
    button.current?.focus();
    start(false);
  }
  function chosen(saved: boolean) {
    setUnsaved(saved ? null : "This choice couldn’t be saved. It holds until you close MilkMySub.");
    again();
  }
  function stop() {
    if (run.current.stopping) return;
    run.current.stopping = true;
    // What still runs is not wanted any more.
    run.current.number++;
    run.current.running = false;
    setBusy(false);
    disconnect(id).then(saved => {
      setConnected(false);
      setResult(null);
      setFailure(null);
      setUnsaved(saved ? null : `This couldn’t be saved, so ${name} connects again when you reopen MilkMySub.`);
      button.current?.focus();
    }, () => setUnsaved("Disconnecting didn’t work. Try again.")).finally(() => { run.current.stopping = false; });
  }

  const latest = useRef({ connected, now });
  latest.current = { connected, now };
  const begin = useRef(start);
  begin.current = start;
  useEffect(() => {
    const current = run.current;
    if (latest.current.connected !== false) begin.current(false);
    function recheck() {
      const { connected, now } = latest.current;
      if (connected === false || current.running || !now) return;
      begin.current(true);
    }
    const listening = onFocus(recheck).catch(() => undefined);
    window.addEventListener("online", recheck);
    return () => {
      current.number++;
      window.removeEventListener("online", recheck);
      void listening.then(unlisten => unlisten?.());
    };
  }, []);

  const off = connected === false;
  const page = !off && now ? pages[now] : undefined;
  return <section aria-label={name} className="provider">
    <div className="name"><span className="tag" data-tag={tags[id]} aria-hidden="true" /><h2>{name}</h2></div>
    <p role="status" className="status">{busy ? `Checking ${name}…`
      : off ? "Not connected" : now ? statusNames[now] : ""}</p>
    <p>{about}</p>
    <div data-testid="result">
      {off ? <p>MilkMySub doesn’t read {name} now. {name} itself is as it was, with its sign-in, and what was already saved here stays.</p>
        : result ? children(result)
        : failure && <p>{failure.until ? <>{name} asked for a pause. It can be read again <Time at={failure.until} />.</>
          : "The check didn’t finish. Try again, or reopen MilkMySub."}</p>}
      {unsaved && <p role="alert">{unsaved}</p>}
    </div>
    <div className="actions">
      {/* Still focusable while busy, so keyboard users keep their place. */}
      <button ref={button} type="button" aria-disabled={busy} onClick={press}>{off ? "Connect" : "Check"} {name}</button>
      {page && <InstallPage page={page === "own" ? id : "node"}
        label={page === "node" ? "Get Node.js" : `Get ${name}`} />}
      {!off && connected && <button type="button" className="quiet" onClick={stop}>Disconnect {name}</button>}
    </div>
    {off ? disconnected : result && after?.(result, again)}
    {!off && now && <Installations id={id} name={name} needed={now === "blocked"} version={result} chosen={chosen} />}
  </section>;
}
