import { useEffect, useState, type FormEvent } from "react";
import type { ReminderChoicesV1 } from "./contracts";
import { chooseReminders, clearHistory, keepHistory, onFocus, readReminderChoices, readReport, saveReport, tryNotification } from "./desktop";

type Choices = ReminderChoicesV1;
/** Undefined while it is read, null when it can’t be. */
function useChoices(): [Choices | null | undefined, (next: Choices) => void] {
  const [choices, setChoices] = useState<Choices | null>();
  useEffect(() => {
    let active = true;
    const look = () => void readReminderChoices().then(
      next => active && setChoices(next), () => active && setChoices(old => old ?? null));
    look();
    const stop = onFocus(look).catch(() => undefined);
    return () => {
      active = false;
      void stop.then(unlisten => unlisten?.());
    };
  }, []);
  return [choices, setChoices];
}
const unreadable = <p role="alert" className="blocked">These settings can’t be read. Reopen MilkMySub to try again.</p>;

const access: Record<Choices["access"], string> = {
  granted: "Your system allows notifications from MilkMySub.",
  denied: "Your system blocks notifications from MilkMySub. Allow them in its notification settings.",
  unknown: "MilkMySub can’t see whether your system shows its notifications.",
  no_service: "Nothing on this computer shows notifications right now.",
};

function ReminderForm({ choices, update }: { choices: Choices; update: (next: Choices) => void }) {
  const [quiet, setQuiet] = useState(choices.quiet !== null);
  const [[from, until], setHours] = useState(choices.quiet ?? ["22:00", "07:00"]);
  const [details, setDetails] = useState(choices.details);
  const [state, setState] = useState<"busy" | "saved" | "failed" | "hours" | null>(null);
  async function save(event: FormEvent) {
    event.preventDefault();
    if (state === "busy") return;
    if (quiet && (!from || !until || from === until)) return setState("hours");
    setState("busy");
    try {
      update(await chooseReminders({ quiet: quiet ? [from, until] : null, details }));
      setState("saved");
    } catch { setState("failed"); }
  }
  const change = <T,>(set: (value: T) => void) => (value: T) => { set(value); setState(null); };
  return <form onSubmit={save} noValidate aria-label="Reminders">
    <label><input type="checkbox" checked={quiet} onChange={e => change(setQuiet)(e.target.checked)} /> Quiet hours</label>
    {quiet && <div className="pair">
      <label>From <input type="time" value={from} aria-invalid={state === "hours" || undefined}
        onChange={e => change(setHours)([e.target.value, until])} /></label>
      <label>To <input type="time" value={until} aria-invalid={state === "hours" || undefined}
        onChange={e => change(setHours)([from, e.target.value])} /></label>
    </div>}
    <small>They use the time zone of each schedule and can cross midnight. A reminder that falls in them comes afterwards, if it still helps.</small>
    <label><input type="checkbox" checked={details} onChange={e => change(setDetails)(e.target.checked)} /> Name the CLI and the time in notifications</label>
    <small>Otherwise a notification only says what kind of reminder it is. Account names and your message are never in one.</small>
    <button aria-disabled={state === "busy"}>Save</button>
    {state === "hours" ? <p role="alert" className="blocked">Enter two different times.</p>
      : state === "failed" ? <p role="alert" className="blocked">This couldn’t be saved. Check free disk space, then try again.</p>
      : <p role="status">{state === "saved" ? "Saved." : ""}</p>}
  </form>;
}

export function Reminders() {
  const [choices, setChoices] = useChoices();
  const [tried, setTried] = useState<boolean | null>(null);
  if (choices === undefined) return null;
  return <section className="desktop reminders" aria-labelledby="reminders">
    <h2 id="reminders">Reminders</h2>
    <p>You switch them on for each schedule under <a href="#schedule">Schedule</a>. They work while scheduling is paused, as long as MilkMySub is running.</p>
    {choices === null ? unreadable : <>
      <p>{access[choices.access]} Reminders also appear inside the app.</p>
      <button className="quiet" onClick={() => tryNotification().then(setTried, () => setTried(false))}>Send a test notification</button>
      <p role="status">{tried === null ? "" : tried
        ? "It was handed to your system. If you don’t see it, check your system’s notification settings."
        : "Your system didn’t take it. Reminders appear only inside the app."}</p>
      <ReminderForm choices={choices} update={setChoices} />
    </>}
  </section>;
}

const periods: [days: number, name: string][] = [
  [0, "Don’t keep it"], [7, "7 days"], [30, "30 days"], [90, "90 days"], [365, "One year"],
];
export function History() {
  const [choices, setChoices] = useChoices();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<"kept" | "cleared" | "failed" | null>(null);
  async function act(work: () => Promise<boolean>, then: "kept" | "cleared") {
    if (busy) return false;
    setBusy(true);
    setDone(null);
    const worked = await work().catch(() => false);
    setBusy(false);
    setDone(worked ? then : "failed");
    return worked;
  }
  if (choices === undefined) return null;
  const days = choices?.retention_days;
  return <section className="desktop history" aria-labelledby="history">
    <h2 id="history">History</h2>
    <p>History is your past usage readings and the reasons for requests that didn’t start.</p>
    {!choices || days === undefined ? unreadable : <>
      <label>Keep history for <select value={days} disabled={busy} onChange={async e => {
        const next = Number(e.target.value);
        if (await act(() => keepHistory(next), "kept")) setChoices({ ...choices, retention_days: next });
      }}>
        {!periods.some(([known]) => known === days) && <option value={days}>{days} days</option>}
        {periods.map(([value, name]) => <option key={value} value={value}>{name}</option>)}
      </select></label>
      <small>Older history is deleted at once.</small>
      {asking ? <div role="group" aria-label="Clear history" className="notice">
        <strong>Clear the history of all providers?</strong>
        <p>This can’t be undone. Your schedules, settings and sign-ins stay. So do the requests under Activity and which reminders were shown: they are what stops a second one for the same workday. Queued tasks, their data and their results stay until you remove them under Schedule.</p>
        <div className="actions">
          <button autoFocus aria-disabled={busy} onClick={async () => { await act(clearHistory, "cleared"); setAsking(false); }}>Clear history</button>
          <button className="quiet" onClick={() => setAsking(false)}>Cancel</button>
        </div>
      </div> : <button className="quiet" onClick={() => { setDone(null); setAsking(true); }}>Clear history…</button>}
    </>}
    {done === "failed" ? <p role="alert" className="blocked">This didn’t work. Check free disk space, then try again.</p>
      : <p role="status">{done === "kept" ? "Saved." : done === "cleared" ? "The history was cleared." : ""}</p>}
  </section>;
}

export function Report() {
  const [text, setText] = useState<string | null>(null);
  const [state, setState] = useState<"busy" | "saved" | "unread" | "unsaved" | null>(null);
  async function show() {
    if (state === "busy") return;
    setState("busy");
    try { setText(await readReport()); setState(null); }
    catch { setState("unread"); }
  }
  async function save() {
    if (state === "busy") return;
    setState("busy");
    try { setState(await saveReport() ? "saved" : null); }
    catch { setState("unsaved"); }
  }
  return <section className="desktop" aria-labelledby="report">
    <h2 id="report">Report a problem</h2>
    <p>A report with versions, capabilities and error codes that you can pass on yourself. It has no account names, messages, schedules, data or results of queued tasks, or paths. MilkMySub never sends it anywhere.</p>
    {text !== null && <>
      <p>The file will contain exactly this:</p>
      <pre tabIndex={0} aria-label="Report">{text}</pre>
    </>}
    <div className="actions">
      <button className="quiet" aria-disabled={state === "busy"} onClick={show}>{text === null ? "Show the report" : "Update the report"}</button>
      {text !== null && <button aria-disabled={state === "busy"} onClick={save}>Save as a file…</button>}
    </div>
    {state === "unread" ? <p role="alert" className="blocked">The report couldn’t be written. Reopen MilkMySub to try again.</p>
      : state === "unsaved" ? <p role="alert" className="blocked">The file couldn’t be saved. Choose another folder, then try again.</p>
      : <p role="status">{state === "saved" ? "The report was saved." : ""}</p>}
  </section>;
}
