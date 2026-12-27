import { useEffect, useRef, useState, type ReactNode } from "react";
import { known } from "./checked";
import type { ActivityV1, OutcomeV1, ProviderIdV1 } from "./contracts";
import { onFocus, onScheduleChange, readActivity, type ActivityFilter } from "./desktop";
import { names, tasks } from "./names";
import { nameOf, ReminderText, useSchedules } from "./Schedule";
import { At, dateText, Why } from "./SchedulePreview";

const STEP = 50;
const outcomes: Record<OutcomeV1, string> = {
  confirmed: "Accepted, reset observed",
  accepted: "Accepted",
  uncertain: "Uncertain, may have been sent",
  failed: "Failed",
  skipped: "Skipped",
  blocked: "Blocked",
  open: "In progress",
};
const everything: ActivityFilter = { provider: null, outcome: null, from: null, until: null };

/** What comes next for each schedule. */
function Next() {
  const { view } = useSchedules();
  const planned = view?.subscriptions.filter(({ saved }) => saved?.complete) ?? [];
  if (!planned.length) return null;
  return <section className="next" aria-labelledby="next">
    <h2 id="next">What comes next</h2>
    <div className="plans">{planned.map(subscription => {
      const { pool, form, uses } = subscription;
      const saved = subscription.saved!;
      const labels = [...new Set(uses.map(({ label }) => known(label)).filter(Boolean))];
      return <div key={JSON.stringify(pool)}>
        <h3>{nameOf(subscription)}{labels.length > 0 && `, ${labels.join(", ")}`}</h3>
        <dl>
          <dt>{saved.enabled ? "Next request" : "Next possible request"}</dt>
          <dd>{saved.next ? <At moment={saved.next.request} /> : "None in the next workdays"}
            {saved.next && !saved.enabled && <small>It isn’t sent while automatic sending is off.</small>}</dd>
          <dt>Next reminder</dt><dd><ReminderText saved={saved} chosen={form.reminder} /></dd>
          <dt>Time zone</dt><dd>{form.zone}</dd>
        </dl>
      </div>;
    })}</div>
    <p><a href="#schedule">Change schedules →</a></p>
  </section>;
}

function Entry({ row }: { row: ActivityV1["rows"][number] }) {
  const { task, provider, uses, work_date, zone, planned, sent, reset, outcome, why } = row;
  const user = uses.find(user => user.provider === provider) ?? (provider ? undefined : uses[0]);
  return <li>
    <h3><time dateTime={planned.at}>{dateText(planned.date, "numeric")}, {planned.time}</time> <span className={outcome}>{outcomes[outcome]}</span></h3>
    <div>
    {task && <p>Queued task: {tasks[task]}</p>}
    <p className="cli">{provider ? names[provider] : "CLI not recorded"}, {(user && known(user.label)) ?? "account name not reported"}</p>
    <p><Why>{why}</Why></p>
    </div>
    <dl>
      {planned.date !== work_date && <><dt>For the workday</dt><dd>{dateText(work_date, "numeric")}</dd></>}
      {(sent || ["accepted", "confirmed", "uncertain"].includes(outcome)) && <>
        <dt>{outcome === "uncertain" ? "May have been sent" : "Sent"}</dt>
        <dd>{sent ? <At moment={sent} day={planned.date} /> : "Time not known"}</dd>
      </>}
      {!task && ["accepted", "confirmed"].includes(outcome) && <>
        <dt>Next reset</dt>
        <dd>{reset ? <><At moment={reset} day={planned.date} />, as reported by the provider</> : "Not observed"}</dd>
      </>}
      <dt>Time zone</dt><dd>{zone}</dd>
    </dl>
  </li>;
}

/** The Activity page. `empty` is shown while there is nothing in the ledger. */
export function Activity({ empty }: { empty: ReactNode }) {
  const [filter, setFilter] = useState(everything);
  const [limit, setLimit] = useState(STEP);
  const [found, setFound] = useState<ActivityV1 | null>();
  const turn = useRef(0);
  const filtered = Object.values(filter).some(Boolean);
  useEffect(() => {
    const look = () => {
      const mine = ++turn.current;
      readActivity(filter, limit).then(
        next => mine === turn.current && setFound(next),
        () => mine === turn.current && setFound(null),
      );
    };
    look();
    const stops = [onScheduleChange(look), onFocus(look)].map(stop => stop.catch(() => undefined));
    return () => {
      turn.current++;
      stops.forEach(stop => void stop.then(unlisten => unlisten?.()));
    };
  }, [filter, limit]);
  function change(part: Partial<ActivityFilter>) {
    setFilter(old => ({ ...old, ...part }));
    setLimit(STEP);
  }
  const date = (name: "from" | "until", label: string) => <label>{label}
    <input type="date" value={filter[name] ?? ""} onChange={e => change({ [name]: e.target.value || null })} /></label>;

  return <>
    <Next />
    {found === undefined ? <p role="status">Reading activity…</p>
      : found && !found.rows.length && !filtered ? empty
      : <section className="activity" aria-labelledby="requests">
        <h2 id="requests">Requests</h2>
        <div className="pair" role="group" aria-label="Filter">
          <label>Provider <select value={filter.provider ?? ""}
            onChange={e => change({ provider: (e.target.value || null) as ProviderIdV1 | null })}>
            <option value="">All</option>
            {Object.entries(names).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
          </select></label>
          <label>Result <select value={filter.outcome ?? ""}
            onChange={e => change({ outcome: (e.target.value || null) as OutcomeV1 | null })}>
            <option value="">All</option>
            {Object.entries(outcomes).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
          </select></label>
          {date("from", "From workday")}
          {date("until", "To workday")}
          {filtered && <button type="button" className="link" onClick={() => change(everything)}>Clear filter</button>}
        </div>
        {found === null ? <p role="alert" className="blocked">Activity couldn’t be read. Reopen MilkMySub to try again.</p> : <>
          <p role="status">{!found.rows.length ? "Nothing matches this filter."
            : found.more ? `The newest ${found.rows.length} are shown.`
            : found.rows.length === 1 ? "1 request." : `${found.rows.length} requests.`}</p>
          <ul>{found.rows.map((row, i) => <Entry key={i} row={row} />)}</ul>
          {found.more && <button className="quiet" onClick={() => setLimit(old => old + STEP)}>Show more</button>}
        </>}
      </section>}
  </>;
}
