import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { known } from "./checked";
import type { ScheduleFormV1, ScheduleRefusedV1, SchedulesV1 } from "./contracts";
import { disableSchedule, enableSchedule, onFocus, onScheduleChange, readSchedules, saveSchedule, skipRequest } from "./desktop";
import { names } from "./names";
import { ScheduleForm } from "./ScheduleForm";
import { At, dateText, Preview, Why } from "./SchedulePreview";

type Subscription = SchedulesV1["subscriptions"][number];
type Saved = NonNullable<Subscription["saved"]>;
type Next = NonNullable<Saved["next"]>;
/** Makes one change and shows what is saved after it. Null when it worked. */
type Change = (work: () => Promise<SchedulesV1>) => Promise<{ refused: ScheduleRefusedV1 | null; view?: SchedulesV1 }>;

const keyOf = ({ pool }: Subscription) => JSON.stringify(pool);
const list = (parts: string[]) => parts.length < 2 ? parts.join("")
  : `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;

export function useSchedules() {
  const [view, setView] = useState<SchedulesV1 | null>();
  // An answer that was asked for before a later one or a change is old.
  const turn = useRef(0);
  const read = useCallback(async () => {
    const mine = ++turn.current;
    const next = await readSchedules().catch(() => null);
    if (mine === turn.current) setView(old => next ?? old ?? null);
    return next;
  }, []);
  useEffect(() => {
    const look = () => void read();
    const stops = [onScheduleChange(look), onFocus(look)].map(stop => stop.catch(() => undefined));
    look();
    return () => {
      turn.current++;
      stops.forEach(stop => void stop.then(unlisten => unlisten?.()));
    };
  }, [read]);
  const change: Change = useCallback(async work => {
    try {
      const next = await work();
      turn.current++;
      setView(next);
      return { refused: null, view: next };
    } catch (error) {
      void read();
      return { refused: isRefused(error) ? error : "not_saved" };
    }
  }, [read]);
  return { view, read, change };
}
// Everything else that can be thrown is an answer that the window can't read.
function isRefused(error: unknown): error is ScheduleRefusedV1 {
  return !(error instanceof Error);
}

function RefusedText({ refused }: { refused: ScheduleRefusedV1 }) {
  return <div role="alert" className="blocked">
    {typeof refused === "object" && "not_possible" in refused
      ? <>Nothing was changed. {refused.not_possible.map(why => <div key={why.reason}><Why>{why}</Why></div>)}</>
      : refused === "outdated" ? "This schedule was changed in the meantime. Check it, then try again."
      : refused === "moved" ? "The next request has changed in the meantime. Check it, then try again."
      : "This couldn’t be saved. Check free disk space, then try again."}
  </div>;
}

function hours(form: ScheduleFormV1) {
  const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].filter((_, i) => form.weekdays[i]);
  return `${list(days)}, ${form.start}–${form.end}`;
}

/** What the user agrees to. It keeps showing that, whatever changes behind it. */
function Confirm({ name, form, next, grace, busy, confirm, cancel }: {
  name: string; form: ScheduleFormV1; next: Next; grace: number; busy: boolean; confirm: () => void; cancel: () => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return <div role="group" aria-label="Confirm automatic sending" className="notice">
    <h3 ref={heading} tabIndex={-1}>Send automatically for {name}?</h3>
    <dl>
      <dt>Message</dt><dd>“{form.message}”, sent with {names[form.provider]}</dd>
      <dt>Work hours</dt><dd>{hours(form)}</dd>
      <dt>Time zone</dt><dd>{form.zone}</dd>
      <dt>First request</dt><dd><At moment={next.request} /></dd>
    </dl>
    <p>A zero usage reading may be rounded. Turn off paid extras with your provider first. Each request uses a little of your subscription’s allowance, including longer limits such as the weekly one. If you turned on paid extra usage with the provider, it could cost money.</p>
    <p>If this computer is asleep or the app is closed at that time, the request can go out up to {grace} minutes late. After that, or once work has started, it’s skipped.</p>
    <p>Changing anything except the reminder switches this off until you confirm again.</p>
    <div className="actions">
      <button aria-disabled={busy} onClick={confirm}>Enable automatic sending</button>
      <button className="quiet" onClick={cancel}>Cancel</button>
    </div>
  </div>;
}

function status({ complete, enabled, outdated }: Saved) {
  if (!complete) return "Incomplete schedule, nothing is sent";
  if (enabled) return "Automatic sending is on";
  if (outdated) return "Automatic sending is off until you confirm the changed schedule";
  return "Schedule saved, automatic sending is off";
}

/** When the app reminds the user to send the first message, or why it doesn’t. */
export function ReminderText({ saved: { reminder }, chosen }: { saved: Saved; chosen: boolean }) {
  if (!chosen) return "Off";
  if (!reminder) return "None until the schedule is complete";
  if (reminder.next) return <><At moment={reminder.next} /><small>Quiet hours and notifications are in <a href="#settings">Settings</a>.</small></>;
  return <>None planned{reminder.why && <small><Why>{reminder.why}</Why></small>}</>;
}

/** Two allowances of one CLI need different names. */
export function nameOf({ uses, model_groups }: Subscription) {
  return (list(uses.map(user => names[user.provider])) || "Unknown CLI")
    + (model_groups.length ? ` (${list(model_groups)})` : "");
}

function Card({ subscription, name, view, change, read }: {
  subscription: Subscription; name: string; view: SchedulesV1; change: Change; read: () => Promise<SchedulesV1 | null>;
}) {
  const id = useId();
  const { pool, uses, form, saved } = subscription;
  /** The revision that is being edited, and which form that is. */
  const [editing, setEditing] = useState<{ base: number; form: number } | null>(null);
  const [confirming, setConfirming] = useState<{ base: number; form: ScheduleFormV1; next: Next } | null>(null);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<ScheduleRefusedV1 | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const revision = saved?.revision ?? 0;
  const revisionIn = (other?: SchedulesV1 | null) =>
    other?.subscriptions.find(found => keyOf(found) === keyOf(subscription))?.saved?.revision ?? 0;

  async function act(work: () => Promise<SchedulesV1>) {
    if (busy) return false;
    setBusy(true);
    setRefused(null);
    const result = await change(work);
    setBusy(false);
    setRefused(result.refused);
    // The open form was based on what this action itself has just replaced.
    const now = revisionIn(result.view);
    if (now) setEditing(old => old && old.base === revision ? { ...old, base: now } : old);
    return !result.refused;
  }
  function close() {
    setEditing(null);
    setConfirming(null);
    heading.current?.focus();
  }
  async function save(edited: ScheduleFormV1) {
    const result = await change(() => saveSchedule(pool, editing!.base, edited));
    if (!result.refused) close();
    return result.refused;
  }

  const next = saved?.next;
  const unseen = uses.filter(user => !user.seen).map(user => names[user.provider]);
  const locked = uses.filter(user => user.locked);
  const ready = saved?.complete && !saved.obstacles.length && next;
  const split = saved?.preview && !editing;
  return <section className={split ? "subscription schedule split" : "subscription schedule"} aria-labelledby={id + "name"}>
    <div className="facts">
    <h2 id={id + "name"} ref={heading} tabIndex={-1}>{name}</h2>
    <p className="status" role="status">{saved ? status(saved) : "No schedule"}</p>
    <ul className="uses">{uses.map(user => <li key={user.provider}>
      {names[user.provider]}: {known(user.label) ?? "account name not reported"}, {known(user.plan) ?? "plan not reported"}
    </li>)}</ul>
    {uses.length > 1 && <p>These CLIs share one allowance, so they have one schedule.</p>}
    {uses.length > 0 && unseen.length === uses.length
      ? <p>{list(unseen)} {unseen.length > 1 ? "don’t" : "doesn’t"} show this subscription right now. Its schedule is kept.</p> : null}

    {saved && !editing && <>
      <dl>
        <dt>Work hours</dt><dd>{hours(form)}</dd>
        <dt>Time zone</dt><dd>{form.zone}{view.zone && view.zone !== form.zone && <small>This computer is set to {view.zone}. The schedule keeps its own zone.</small>}</dd>
        <dt>Message</dt><dd>“{form.message}”</dd>
        <dt>{saved.enabled ? "Next request" : "Next possible request"}</dt>
        <dd>{next ? <At moment={next.request} /> : "None in the days shown below"}
          {next && !saved.enabled && <small>It isn’t sent while automatic sending is off.</small>}</dd>
        <dt>Reminder</dt><dd><ReminderText saved={saved} chosen={form.reminder} /></dd>
      </dl>
      {saved.skipped && <p>The request for {dateText(saved.skipped)} is skipped.</p>}
    </>}
    {!saved && !editing && locked.length > 0 && <div>
      <p>You can plan and preview requests here, but not send them automatically yet.</p>
      <ul>{[...new Map(locked.map(user => [user.locked!.reason, user.locked!])).values()]
        .map(why => <li key={why.reason}><Why>{why}</Why></li>)}</ul>
    </div>}

    {saved && !saved.enabled && !editing && !confirming && !ready && <div id={id + "why"} className="obstacles">
      <h3>Why automatic sending can’t be enabled</h3>
      <ul>{saved.obstacles.length ? saved.obstacles.map(why => <li key={why.reason}><Why>{why}</Why></li>)
        : <li>None of the days shown has a request left that would help.</li>}</ul>
      {!form.reminder && <p>You can choose a reminder under “Edit schedule”. It doesn’t need automatic sending.</p>}
    </div>}

    {confirming && <Confirm name={name} form={confirming.form} next={confirming.next} grace={view.grace_minutes} busy={busy}
      cancel={close} confirm={async () => {
        await act(() => enableSchedule(pool, confirming.base, confirming.next.request.at));
        close();
      }} />}
    {refused && <RefusedText refused={refused} />}
    <div className="actions">
      {!editing && !confirming && <button className={saved ? "quiet" : undefined}
        onClick={() => { setRefused(null); setEditing({ base: revision, form: 0 }); }}>{saved ? "Edit schedule" : "Set up a schedule"}</button>}
      {saved && !saved.enabled && !editing && !confirming && <button aria-disabled={busy || !ready}
        aria-describedby={ready ? undefined : id + "why"}
        onClick={() => { if (ready && !busy) { setRefused(null); setConfirming({ base: revision, form, next }); } }}>
        Enable automatic sending</button>}
      {saved?.enabled && <button aria-disabled={busy}
        onClick={async () => { await act(() => disableSchedule(pool)); if (!editing) heading.current?.focus(); }}>Switch off automatic sending</button>}
      {saved && !editing && !confirming && (saved.skipped
        ? <button className="quiet" aria-disabled={busy} onClick={() => act(() => skipRequest(pool, revision, null))}>Undo skip</button>
        : next && <button className="quiet" aria-disabled={busy}
          onClick={() => act(() => skipRequest(pool, revision, next.work_date))}>Skip next request</button>)}
    </div>
    </div>

    {editing && <ScheduleForm key={editing.form} subscription={subscription} zone={view.zone} save={save} cancel={close}
      reload={async () => {
        const now = await read();
        if (now) setEditing({ base: revisionIn(now), form: editing.form + 1 });
      }} />}
    {saved?.preview && !editing && <Preview preview={saved.preview} zone={form.zone} />}
  </section>;
}

function OffForAll({ change, unsaved }: { change: Change; unsaved: boolean }) {
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<ScheduleRefusedV1 | "off" | null>(null);
  async function off() {
    if (busy) return;
    setBusy(true);
    setDone((await change(() => disableSchedule(null))).refused ?? "off");
    setBusy(false);
  }
  return <>
    <button aria-disabled={busy} onClick={off}>Switch off all schedules</button>
    {done && done !== "off" && <RefusedText refused={done} />}
    <p role="status">{done === "off" && !unsaved ? "All schedules are switched off." : ""}</p>
  </>;
}

/** The schedule page. `empty` is shown while there is nothing to plan for. */
export function Schedules({ empty }: { empty: ReactNode }) {
  const { view, read, change } = useSchedules();
  if (view === undefined) return <p role="status">Reading schedules…</p>;
  if (view === null) return <div role="alert" className="notice">
    <strong>The schedules couldn’t be shown</strong>
    <p>You can still pause everything below.</p>
    <button onClick={() => void read()}>Try again</button>
  </div>;
  return <>
    {(!view.readable || view.unsaved) && <div className="notice">
      <strong>{view.readable ? "Switching off couldn’t be saved" : "The saved schedules can’t be read"}</strong>
      {!view.readable && <p>Nothing is sent as long as they can’t be read.</p>}
      {view.unsaved && <p>Automatic sending is off now, but this isn’t saved yet. The app keeps trying. If you quit before it works, the schedule could be on again next time.</p>}
      <OffForAll change={change} unsaved={view.unsaved} />
    </div>}
    {view.readable && !view.subscriptions.length && empty}
    {view.subscriptions.map((subscription, i) => {
      const name = nameOf(subscription);
      const same = view.subscriptions.slice(0, i).filter(other => nameOf(other) === name).length;
      return <Card key={keyOf(subscription)} {...{ subscription, view, change, read }}
        name={same ? `${name} (${same + 1})` : name} />;
    })}
    {view.unplanned.length > 0 && <section>
      <h2>Not available for a schedule</h2>
      <ul>{view.unplanned.map(({ provider, why }, i) => <li key={i}><strong>{names[provider]}:</strong> <Why>{why}</Why></li>)}</ul>
      <p>The app can’t remind you for these either. To send the first message yourself, set an alarm or a calendar entry.</p>
    </section>}
  </>;
}
