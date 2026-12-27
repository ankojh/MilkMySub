import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from "react";
import { known } from "./checked";
import type { QueueLimitsV1, QueuePackageV1, QueueResultV1, QueueTaskFormV1, QueueV1, ScheduleRefusedV1 } from "./contracts";
import {
  addQueueTask, approveQueueTask, changeQueueTask, editQueueTask, onFocus, onScheduleChange, previewQueueTask, readQueue, readQueueResult,
  replaceQueueInput, setQueueLimits, switchQueue, type QueueAction,
} from "./desktop";
import { names, tasks as kinds } from "./names";
import { Why } from "./SchedulePreview";
import { localTime } from "./Usage";

type Queued = QueueV1["tasks"][number];
type Account = QueueV1["accounts"][number];
/** Null when it worked. */
type Change = (work: () => Promise<QueueV1>) => Promise<ScheduleRefusedV1 | null>;

const ended: Record<NonNullable<Queued["outcome"]>, [state: string, text: string]> = {
  accepted: ["Done", "The provider answered. The app never runs this task again."],
  failed: ["Not sent", "The app could not send this task. It never runs this task again. Add it again if you still need it."],
  uncertain: ["Uncertain, may have been sent", "The app stopped this task or got no clear answer. The task can have used allowance. A stop does not give that back. The app never runs this task again."],
};
const keyOf = ({ provider, pool }: Pick<Account, "provider" | "pool">) => JSON.stringify([provider, pool]);
const nameOf = ({ provider, label, plan, model_groups }: Account) => `${names[provider]}: ${known(label) ?? "account name not reported"}, ${
  known(plan) ?? "plan not reported"}${model_groups.length ? ` (${model_groups.join(", ")})` : ""}`;
const refusedOf = (error: unknown): ScheduleRefusedV1 => error instanceof Error ? "not_saved" : error as ScheduleRefusedV1;

/** What blocks a task depends on the clock, so it is read again while the page is open. */
function useQueue() {
  const [view, setView] = useState<QueueV1 | null>();
  const turn = useRef(0);
  const read = useCallback(() => {
    const mine = ++turn.current;
    readQueue().then(next => mine === turn.current && setView(next), () => mine === turn.current && setView(null));
  }, []);
  useEffect(() => {
    const stops = [onScheduleChange(read), onFocus(read)].map(stop => stop.catch(() => undefined));
    const timer = setInterval(read, 30_000);
    read();
    return () => {
      turn.current++;
      clearInterval(timer);
      stops.forEach(stop => void stop.then(unlisten => unlisten?.()));
    };
  }, [read]);
  const change: Change = useCallback(async work => {
    try {
      const next = await work();
      turn.current++;
      setView(next);
      return null;
    } catch (error) {
      read();
      return refusedOf(error);
    }
  }, [read]);
  return { view, change };
}

function Refused({ why }: { why: ScheduleRefusedV1 | null }) {
  if (!why) return null;
  return <div role="alert" className="blocked">{typeof why === "string"
    ? why === "not_saved" ? "This could not be saved. Check free disk space, then try again."
      : "This task changed in the meantime. Read it again, then try again."
    : "problems" in why ? why.problems.map(({ field, text }) => <p key={field} className="blocked">{text}</p>)
    : why.not_possible.map(why => <div key={why.reason}><Why>{why}</Why></div>)}</div>;
}
const wrong = (why: ScheduleRefusedV1 | null, field: string) =>
  why !== null && typeof why === "object" && "problems" in why && why.problems.some(problem => problem.field === field) || undefined;

const unreadable = <p role="alert" className="blocked">The task queue cannot be read. No task can run. Reopen MilkMySub to try again.</p>;

function Limits({ saved, change }: { saved: QueueLimitsV1; change: Change }) {
  const [form, setForm] = useState(saved);
  const [why, setWhy] = useState<ScheduleRefusedV1 | null>(null);
  const [state, setState] = useState<"busy" | "saved" | null>(null);
  async function save(event: FormEvent) {
    event.preventDefault();
    if (state === "busy") return;
    setState("busy");
    const refused = await change(() => setQueueLimits(form));
    setWhy(refused);
    setState(refused ? null : "saved");
  }
  const input = (field: keyof QueueLimitsV1, label: string) => <label>{label} <input inputMode="numeric" name={field}
    value={form[field]} aria-invalid={wrong(why, field)}
    onChange={e => { setForm({ ...form, [field]: e.target.value }); setState(null); }} /></label>;
  return <form onSubmit={save} noValidate aria-label="Limits of the queue">
    <h3>When a task may run</h3>
    {input("reset_minutes", "Less than this many minutes to the reset of the short limit")}
    {input("short_left", "More than this percentage left of the short limit")}
    {input("idle_minutes", "At least this many minutes since you used the computer")}
    {input("long_left", "More than this percentage left of the weekly limit and each other long limit")}
    <h3>Results</h3>
    {input("result_days", "Delete a result after this many days")}
    <button aria-disabled={state === "busy"}>Save limits</button>
    <Refused why={why} />
    <p role="status">{state === "saved" ? "Saved." : ""}</p>
  </form>;
}

/** The switch of the queue. It is apart from every schedule. */
export function QueueSettings() {
  const { view, change } = useQueue();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<ScheduleRefusedV1 | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  async function turn(on: boolean) {
    if (busy) return;
    setBusy(true);
    setWhy(await change(() => switchQueue(on)));
    setBusy(false);
    setAsking(false);
    heading.current?.focus();
  }
  if (view === undefined) return null;
  return <section className="desktop reminders queue" aria-labelledby="queue-settings">
    <h2 id="queue-settings" ref={heading} tabIndex={-1}>Task queue</h2>
    <p>The queue is for short, read-only tasks that use allowance before it resets. The app sends the data that you approve and shows the answer. In this version, the app is not cleared to run tasks with any provider. Thus it runs no task.</p>
    {view === null ? unreadable : <>
      <p className="status" role="status">{view.on ? "The task queue is on." : "The task queue is off."}</p>
      {view.on ? <>
        <p>Add and approve tasks under <a href="#schedule">Schedule</a>.</p>
        <button className="quiet" aria-disabled={busy} onClick={() => turn(false)}>Switch off the task queue</button>
        <small>This ends all approvals. The tasks and their data stay until you remove them.</small>
        <Limits saved={view.limits} change={change} />
      </> : asking ? <div role="group" aria-label="Switch on the task queue" className="notice">
        <strong>Switch on the task queue?</strong>
        <p>A task uses your allowance. It also uses your weekly or monthly allowance, even if the short limit resets soon.</p>
        <p>The app runs at most one task in each usage period, and only while you are away from the computer. It stops the task when you come back. A stopped task can have used allowance, and the app cannot give that back.</p>
        <p>This consent is only for the queue. It does not change a schedule, and a schedule does not switch on the queue.</p>
        <p>You select one file for each task. The app keeps a copy on this computer. You read the data and approve each task yourself.</p>
        <div className="actions">
          <button autoFocus aria-disabled={busy} onClick={() => turn(true)}>Switch on the task queue</button>
          <button className="quiet" onClick={() => setAsking(false)}>Cancel</button>
        </div>
      </div> : <button className="quiet" onClick={() => { setWhy(null); setAsking(true); }}>Set up the task queue…</button>}
    </>}
    <Refused why={why} />
  </section>;
}

function TaskForm({ view, task, save, cancel }: {
  view: QueueV1; task?: Queued; save: (form: QueueTaskFormV1) => Promise<ScheduleRefusedV1 | null>; cancel: () => void;
}) {
  const [kind, setKind] = useState<Queued["kind"]>(task?.kind ?? "review_diff");
  const [account, setAccount] = useState(task ? keyOf(task) : view.accounts.length === 1 ? keyOf(view.accounts[0]) : "");
  const [minutes, setMinutes] = useState(String(task?.minutes ?? 10));
  const [why, setWhy] = useState<ScheduleRefusedV1 | null>(null);
  const [busy, setBusy] = useState(false);
  const chosen = view.accounts.find(other => keyOf(other) === account);
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    if (!chosen) return setWhy({ problems: [{ field: "pool", text: "Choose a subscription." }] });
    setBusy(true);
    const refused = await save({ kind, provider: chosen.provider, pool: chosen.pool, minutes });
    setBusy(false);
    setWhy(refused);
  }
  return <form onSubmit={submit} noValidate aria-label={task ? "Edit task" : "Add a task"}>
    <label>Task <select autoFocus value={kind} onChange={e => setKind(e.target.value as Queued["kind"])}>
      {Object.entries(kinds).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
    </select></label>
    <label>Subscription <select value={chosen ? account : ""} aria-invalid={wrong(why, "pool")} onChange={e => setAccount(e.target.value)}>
      <option value="" disabled>Choose a subscription</option>
      {view.accounts.map(other => <option key={keyOf(other)} value={keyOf(other)}>{nameOf(other)}</option>)}
    </select></label>
    <label>Time limit in minutes <input inputMode="numeric" value={minutes} aria-invalid={wrong(why, "minutes")}
      onChange={e => setMinutes(e.target.value)} /></label>
    <small>From 1 to {view.most_minutes} minutes. The task must also end {view.margin_minutes} minutes before the reset.</small>
    {task ? <small>A change ends the approval. Read and approve the task again.</small>
      : <small>Next, select one text file of at most {view.most_bytes / 1024} KB. The app reads only that file.</small>}
    <div className="actions">
      <button aria-disabled={busy}>{task ? "Save task" : "Select a file…"}</button>
      <button type="button" className="quiet" onClick={cancel}>Cancel</button>
    </div>
    <Refused why={why} />
  </form>;
}

function Data({ task, shown, busy, approve, close }: {
  task: Queued; shown: QueuePackageV1; busy: boolean; approve: () => void; close: () => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return <div role="group" aria-label="Data for this task" className="notice">
    <h4 ref={heading} tabIndex={-1}>{task.outcome ? `Data for ${names[task.provider]}` : `Approve this data for ${names[task.provider]}?`}</h4>
    <dl>
      <dt>Account</dt><dd>{task.account ? nameOf(task.account) : "Not shown by the CLI now"}</dd>
      <dt>Task</dt><dd>{kinds[task.kind]}, at most {task.minutes} minutes</dd>
      <dt>Size</dt><dd>{shown.bytes} bytes</dd>
      {shown.replaced > 0 && <><dt>Private paths</dt><dd>{shown.replaced} replaced</dd></>}
    </dl>
    <p>The app would send exactly this text and no other file. The CLI can add its own instructions.</p>
    <pre tabIndex={0} aria-label="Data to send">{shown.text}</pre>
    <p>The app refuses files with known types of credentials and replaces private paths. It can miss some. Read all the text before you approve it.</p>
    <p>The approval ends if you change the file, the account or the task.</p>
    <div className="actions">
      {!task.approved && !task.outcome && <button aria-disabled={busy} onClick={approve}>Approve this task</button>}
      <button className="quiet" onClick={close}>Close</button>
    </div>
  </div>;
}

/** Plain text only. A model wrote it, so nothing in it is a link or a style. */
function Result({ shown, close }: { shown: QueueResultV1; close: () => void }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return <div role="group" aria-label="Result of this task" className="notice">
    <h4 ref={heading} tabIndex={-1}>Result from <time dateTime={shown.at}>{localTime(shown.at)}</time></h4>
    <p>A model wrote this text. It can be wrong. Check it before you use it.</p>
    <pre tabIndex={0} aria-label="Result">{shown.text}</pre>
    {shown.cut && <p>The result was too long. The app did not keep the end.</p>}
    <div className="actions"><button className="quiet" onClick={close}>Close</button></div>
  </div>;
}

function Task({ task, index, view, change, removed }: {
  task: Queued; index: number; view: QueueV1; change: Change; removed: () => void;
}) {
  const id = useId();
  const [shown, setShown] = useState<QueuePackageV1 | null>(null);
  const [result, setResult] = useState<QueueResultV1 | null>(null);
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<ScheduleRefusedV1 | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  async function act(work: () => Promise<QueueV1>) {
    if (busy) return false;
    setBusy(true);
    const refused = await change(work);
    setBusy(false);
    setWhy(refused);
    // What is on screen may be old now.
    setShown(null);
    return !refused;
  }
  async function look(work: () => Promise<void>) {
    if (busy) return;
    setWhy(null);
    try { await work(); }
    catch (error) { setWhy(refusedOf(error)); }
  }
  const lookAtData = () => look(async () => setShown(await previewQueueTask(task.id)));
  const lookAtResult = () => look(async () => setResult(await readQueueResult(task.id)));
  const button = (action: QueueAction, name: string, off = false) => <button className="quiet" aria-disabled={busy || off}
    onClick={async () => {
      if (off) return;
      const done = await act(() => changeQueueTask(task.id, action));
      if (done && action === "remove") removed();
    }}>{name}</button>;
  const close = () => { setShown(null); setResult(null); setEditing(false); heading.current?.focus(); };
  const over = task.outcome && ended[task.outcome];
  const state = task.running ? "Running now" : over ? over[0] : task.cancelled ? "Cancelled. Approve it to use it again." : !task.approved ? "Not approved"
    : task.paused ? "Approved, paused" : "Approved";
  return <li aria-labelledby={id}>
    <h3 id={id} ref={heading} tabIndex={-1}>{index + 1}. {kinds[task.kind]}: {task.file}</h3>
    <p className="status">{state}</p>
    <p>{task.account ? nameOf(task.account) : `${names[task.provider]}: the CLI does not show this account now`}. Time limit: {task.minutes} min.</p>
    {task.running ? <p>The app stops this task when you use the computer. A stopped task can have used allowance.</p>
      : over ? <p>{over[1]}</p> : task.blocked.length ? <>
      <h4>Why it cannot run now</h4>
      <ul>{task.blocked.map(why => <li key={why.reason}><Why>{why}</Why></li>)}</ul>
    </> : <p>Nothing blocks this task now.</p>}
    {editing ? <TaskForm view={view} task={task} cancel={close} save={async form => {
      const refused = await change(() => editQueueTask(task.id, form));
      if (!refused) close();
      return refused;
    }} /> : shown ? <Data task={task} shown={shown} busy={busy} close={close}
      approve={async () => { await act(() => approveQueueTask(task.id, shown.digest)); heading.current?.focus(); }} />
    : result ? <Result shown={result} close={close} />
    : task.running || over ? <div className="actions">
      {task.running && !task.cancelled && button("cancel", "Stop task")}
      {task.has_result && <>
        <button aria-disabled={busy} onClick={lookAtResult}>Show result</button>
        {button("delete_result", "Delete result")}
      </>}
      {!task.running && <button className="quiet" aria-disabled={busy} onClick={lookAtData}>Show the data</button>}
      {button("remove", "Remove task and data")}
    </div>
    : <div className="actions">
      <button aria-disabled={busy} onClick={lookAtData}>{task.approved ? "Show the data" : "Read and approve…"}</button>
      {button("up", "Move up", index === 0)}
      {button("down", "Move down", index === view.tasks.length - 1)}
      {task.paused ? button("resume", "Resume") : button("pause", "Pause")}
      <button className="quiet" aria-disabled={busy} onClick={() => { setWhy(null); setEditing(true); }}>Edit</button>
      <button className="quiet" aria-disabled={busy} onClick={() => act(() => replaceQueueInput(task.id))}>Select another file…</button>
      {!task.cancelled && button("cancel", "Cancel task")}
      {button("remove", "Remove task and data")}
    </div>}
    <Refused why={why} />
  </li>;
}

/** The tasks on the schedule page. Nothing is shown before the user wants a queue. */
export function Queue() {
  const { view, change } = useQueue();
  const [adding, setAdding] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  if (view === undefined) return null;
  if (view !== null && !view.on && !view.tasks.length) return null;
  const close = () => { setAdding(false); heading.current?.focus(); };
  const running = view?.tasks.find(task => task.running);
  const first = view?.tasks.find(task => task.id === view.first);
  return <section className="subscription schedule queue" aria-labelledby="queue">
    <h2 id="queue" ref={heading} tabIndex={-1}>Task queue</h2>
    {view === null ? unreadable : <>
      <p className="status" role="status">{running ? `Running now: ${kinds[running.kind]}, ${running.file}`
        : first ? `Next: ${kinds[first.kind]}, ${first.file}`
        : view.tasks.length ? "No task can run now" : "The queue is empty"}</p>
      <p>The app checks the tasks from first to last and takes the first one that nothing blocks. It runs at most one in each usage period. In this version, the app is not cleared to run tasks with any provider. Thus it runs no task.</p>
      <small>Checked <time dateTime={view.checked_at}>{localTime(view.checked_at)}</time>. Change the limits in <a href="#settings">Settings</a>.</small>
      <ol>{view.tasks.map((task, index) => <Task key={task.id} {...{ task, index, view, change }}
        removed={() => heading.current?.focus()} />)}</ol>
      {!view.on ? <p>The queue is off. Switch it on in <a href="#settings">Settings</a> to add or approve tasks.</p>
        : adding ? <TaskForm view={view} cancel={close} save={async form => {
          const refused = await change(() => addQueueTask(form));
          if (!refused) close();
          return refused;
        }} /> : view.accounts.length ? <button onClick={() => setAdding(true)}>Add a task…</button>
        : <p>Connect a subscription in <a href="#settings">Settings</a> to add a task.</p>}
    </>}
  </section>;
}
