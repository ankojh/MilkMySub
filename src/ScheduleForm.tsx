import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import type { PreviewV1, ScheduleFormV1, ScheduleRefusedV1, SchedulesV1 } from "./contracts";
import { previewSchedule, readTimeZones } from "./desktop";
import { names } from "./names";
import { Preview } from "./SchedulePreview";

type Form = ScheduleFormV1;
type Problems = Record<string, string>;
const weekdays = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MAX_MESSAGE = 120;

/** What an input needs so that its error and hint are read with it. */
type Tied = { name: string; "aria-invalid"?: true; "aria-describedby"?: string };

/** Edits a copy. Nothing is saved before `save`, and cancelling drops the copy. */
export function ScheduleForm({ subscription, zone, save, cancel, reload }: {
  subscription: SchedulesV1["subscriptions"][number]; zone: string | null;
  save: (form: Form) => Promise<ScheduleRefusedV1 | null>; cancel: () => void; reload: () => void;
}) {
  const prefix = useId();
  const [form, setForm] = useState<Form>(subscription.form);
  const [zones, setZones] = useState<string[]>([]);
  const [problems, setProblems] = useState<Problems>({});
  const [failed, setFailed] = useState<"outdated" | "not_saved" | null>(null);
  const [busy, setBusy] = useState(false);
  const [preview, setPreview] = useState<{ of: PreviewV1; zone: string } | null>(null);
  const element = useRef<HTMLFormElement>(null);
  const { pool, uses } = subscription;
  const change = (part: Partial<Form>) => setForm(old => ({ ...old, ...part }));

  useEffect(() => {
    let active = true;
    element.current?.querySelector<HTMLElement>("input, select")?.focus();
    // Without the list, the zones that are known already can still be chosen.
    readTimeZones().then(all => active && setZones(all), () => {});
    return () => { active = false; };
  }, []);

  useEffect(() => {
    let active = true;
    const timer = setTimeout(() => {
      previewSchedule(pool, form).then(
        of => active && setPreview({ of, zone: form.zone }),
        () => active && setPreview(null),
      );
    }, 250);
    return () => {
      active = false;
      clearTimeout(timer);
    };
    // The pool of a form never changes, but every view brings a new object for it.
  }, [form]);

  useEffect(() => {
    element.current?.querySelector<HTMLElement>("[aria-invalid]")?.focus();
  }, [problems]);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setFailed(null);
    const refused = await save(form);
    // Saved: the form is gone.
    if (!refused) return;
    setBusy(false);
    const found = typeof refused === "object" && "problems" in refused ? refused.problems : [];
    setProblems(Object.fromEntries(found.map(({ field, text }) => [field, text])));
    if (!found.length) setFailed(refused === "outdated" ? "outdated" : "not_saved");
  }

  const idOf = (name: string, kind: string) => `${prefix}${name}-${kind}`;
  const tied = (name: string, hint = false): Tied => ({
    name,
    ...(problems[name] ? { "aria-invalid": true } : {}),
    "aria-describedby": [problems[name] && idOf(name, "error"), hint && idOf(name, "hint")]
      .filter(Boolean).join(" ") || undefined,
  });
  const error = (name: string) => problems[name] &&
    <p id={idOf(name, "error")} className="blocked">{problems[name]}</p>;
  const hint = (name: string, text: ReactNode) => <small id={idOf(name, "hint")}>{text}</small>;
  const text = (name: "start" | "end" | "active_minutes" | "reserve", type: "time" | "text", hinted = false) =>
    <input type={type} inputMode={type === "text" ? "numeric" : undefined} value={form[name]}
      onChange={e => change({ [name]: e.target.value })} {...tied(name, hinted)} />;
  const without = <T,>(list: T[], index: number) => list.filter((_, i) => i !== index);
  const replace = <T,>(list: T[], index: number, value: T) => list.map((old, i) => i === index ? value : old);
  /** After a removal the errors belong to other rows, and the button is gone. */
  function removed(part: Partial<Form>, add: string) {
    change(part);
    setProblems({});
    element.current?.querySelector<HTMLElement>(`[data-add="${add}"]`)?.focus();
  }

  const senders = [...new Set([...uses.map(user => user.provider), form.provider])];
  const first = [...new Set([zone, form.zone].filter(name => name !== null && name !== ""))] as string[];
  const automatic = form.request === null;
  const length = [...form.message.trim()].length;
  return <form ref={element} noValidate onSubmit={submit} aria-label="Schedule">
    {senders.length > 1 && <label>CLI that sends the request
      <select value={form.provider} {...tied("provider")}
        onChange={e => change({ provider: e.target.value as Form["provider"] })}>
        {senders.map(provider => <option key={provider} value={provider}>{names[provider]}</option>)}
      </select></label>}
    {error("provider")}

    <fieldset aria-describedby={tied("weekdays")["aria-describedby"]}>
      <legend>Workdays</legend>
      <div className="choices">{weekdays.map((day, i) => <label key={day}>
        <input type="checkbox" checked={form.weekdays[i]} {...tied("weekdays")}
          onChange={e => change({ weekdays: replace(form.weekdays, i, e.target.checked) })} /> {day}</label>)}</div>
      {error("weekdays")}
    </fieldset>

    <fieldset>
      <legend>Hours</legend>
      <div className="pair">
        <label>Work starts {text("start", "time")}</label>
        <label>Work ends {text("end", "time", true)}</label>
      </div>
      {error("start")}{error("end")}
      {hint("end", "An end before the start is on the next day.")}
      <label>Time zone
        <select value={form.zone} onChange={e => change({ zone: e.target.value })} {...tied("zone", true)}>
          {!form.zone && <option value="">Choose a time zone</option>}
          {first.map(name => <option key={name} value={name}>{name === zone ? `This computer: ${name}` : name}</option>)}
          {zones.filter(name => !first.includes(name)).map(name => <option key={name}>{name}</option>)}
        </select></label>
      {error("zone")}
      {hint("zone", "The schedule keeps this zone, also when you travel.")}
    </fieldset>

    <fieldset>
      <legend>Breaks (optional)</legend>
      {form.breaks.map((pause, i) => <div key={i}>
        <div className="pair">
          <label>Break {i + 1} starts <input type="time" value={pause.start} {...tied(`breaks.${i}`)}
            onChange={e => change({ breaks: replace(form.breaks, i, { ...pause, start: e.target.value }) })} /></label>
          <label>Break {i + 1} ends <input type="time" value={pause.end} {...tied(`breaks.${i}`)}
            onChange={e => change({ breaks: replace(form.breaks, i, { ...pause, end: e.target.value }) })} /></label>
          <button type="button" className="link" aria-label={`Remove break ${i + 1}`}
            onClick={() => removed({ breaks: without(form.breaks, i) }, "break")}>Remove</button>
        </div>
        {error(`breaks.${i}`)}
      </div>)}
      <button type="button" className="quiet" data-add="break"
        onClick={() => change({ breaks: [...form.breaks, { start: "", end: "" }] })}>Add a break</button>
    </fieldset>

    <fieldset>
      <legend>Days off (optional)</legend>
      {form.days_off.map((day, i) => <div key={i}>
        <div className="pair">
          <label>Day off {i + 1} <input type="date" value={day} {...tied(`days_off.${i}`)}
            onChange={e => change({ days_off: replace(form.days_off, i, e.target.value) })} /></label>
          <button type="button" className="link" aria-label={`Remove day off ${i + 1}`}
            onClick={() => removed({ days_off: without(form.days_off, i) }, "day")}>Remove</button>
        </div>
        {error(`days_off.${i}`)}
      </div>)}
      <small>For work past midnight, choose the date on which it starts.</small>
      <button type="button" className="quiet" data-add="day"
        onClick={() => change({ days_off: [...form.days_off, ""] })}>Add a day off</button>
    </fieldset>

    <fieldset>
      <legend>Early request</legend>
      <label><input type="radio" name={prefix + "mode"} checked={automatic}
        onChange={() => change({ request: null })} /> Find the time for me</label>
      <label><input type="radio" name={prefix + "mode"} checked={!automatic}
        onChange={() => change({ request: "" })} /> Choose the time</label>
      {!automatic && <>
        <label>Request at <input type="time" value={form.request ?? ""} {...tied("request", true)}
          onChange={e => change({ request: e.target.value })} /></label>
        {error("request")}
        {hint("request", "A time after the start of work is on the day before. If a request at this time wouldn’t reduce your waiting, the app skips it.")}
      </>}
      <label>Minutes of work until you usually reach the short limit{!automatic && " (optional)"}
        {text("active_minutes", "text", true)}</label>
      {error("active_minutes")}
      {hint("active_minutes", "Your own estimate, for example 180 for three hours. The provider doesn’t report it.")}
      <label>Keep this much of every limit in reserve, in percent {text("reserve", "text", true)}</label>
      {error("reserve")}
      {hint("reserve", "The app sends nothing when less than this is left.")}
    </fieldset>

    <fieldset>
      <legend>Message</legend>
      <label>Text to send <input type="text" autoComplete="off" value={form.message} {...tied("message", true)}
        onChange={e => change({ message: e.target.value })} /></label>
      {error("message")}
      {hint("message", <>{length} of {MAX_MESSAGE} characters. Some emoji count as more than one. The text is stored on this
        computer without encryption and goes to your provider, so don’t enter passwords or other secrets.</>)}
    </fieldset>

    <fieldset>
      <legend>Reminder</legend>
      <label><input type="checkbox" checked={form.reminder} {...tied("reminder", true)}
        onChange={e => change({ reminder: e.target.checked })} /> Remind me to send the first message myself</label>
      {hint("reminder", "Works while automatic sending is off or paused, as long as MilkMySub is running. It also tells you before a limit resets during work, when your sign-in has expired and when a planned request didn’t start: at most one of each kind per workday. It never sends anything.")}
    </fieldset>

    <p>{subscription.saved?.enabled
      ? "Saving a change switches automatic sending off until you confirm the schedule again. Changing only the reminder doesn’t."
      : "Saving doesn’t switch automatic sending on."}</p>
    {failed && <p role="alert" className="blocked">{failed === "outdated"
      ? "This schedule was changed after you opened it, so your changes weren’t saved. Load the current one and make them again."
      : "Your changes couldn’t be saved. The saved schedule hasn’t changed. Check free disk space, then try again."}</p>}
    {Object.keys(problems).length > 0 && <p role="alert" className="blocked">Nothing was saved. Correct the marked fields.</p>}
    <div className="actions">
      <button aria-disabled={busy}>Save schedule</button>
      <button type="button" className="quiet" onClick={cancel}>Cancel</button>
      {failed === "outdated" && <button type="button" className="quiet" onClick={reload}>Load the current schedule</button>}
    </div>
    <p>{preview ? "This preview shows your changes. They aren’t saved yet." : "The preview appears once every field is filled in correctly."}</p>
    {preview && <Preview preview={preview.of} zone={preview.zone} />}
  </form>;
}
