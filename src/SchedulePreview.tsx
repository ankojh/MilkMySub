import type { ExplanationV1, MomentV1, PreviewV1 } from "./contracts";
import { Time } from "./checked";

/** Only writes the date. The host has already put it in the schedule’s zone. */
export function dateText(date: string, year?: "numeric") {
  return new Date(date + "T12:00:00Z").toLocaleDateString(undefined,
    { weekday: "short", day: "numeric", month: "short", year, timeZone: "UTC" });
}
export function duration(minutes: number) {
  const [hours, rest] = [Math.floor(minutes / 60), minutes % 60];
  return [hours > 0 && `${hours} h`, (rest > 0 || !hours) && `${rest} min`].filter(Boolean).join(" ");
}
/** Names the date when it is not that of the workday. */
export function At({ moment, day }: { moment: MomentV1; day?: string }) {
  return <time dateTime={moment.at}>{moment.date !== day && dateText(moment.date) + ", "}{moment.time}</time>;
}
export function Why({ children: { reason, instead } }: { children: ExplanationV1 }) {
  return <>{reason} {instead}</>;
}

type Day = PreviewV1["days"][number];
type Timeline = NonNullable<Day["estimate"]>["regular"];
const activities = { working: "Working", waiting: "Waiting", break: "Break" };

function Line({ name, line, day }: { name: string; line: Timeline; day: string }) {
  return <div className="timeline">
    <h4>{name}: {line.wait_minutes ? `about ${duration(line.wait_minutes)} of waiting` : "no waiting"}</h4>
    <div className="bar" aria-hidden="true">{line.stretches.map((part, i) => {
      const length = duration(Math.round(part.seconds / 60));
      return <div key={i} className={part.activity} style={{ flexGrow: part.seconds }}
        title={`${activities[part.activity]} ${part.from.time}–${part.until.time}, ${length}`}>
        <b><span><span className="name">{activities[part.activity]} </span>{length}</span></b>
      </div>;
    })}</div>
    <ul>{line.stretches.map((part, i) => <li key={i} className={part.activity}>
      {activities[part.activity]} <At moment={part.from} day={day} />–<At moment={part.until} day={part.from.date} />
    </li>)}</ul>
  </div>;
}

function outcome(day: Day) {
  if (day.free === "day_off") return "Day off, no request";
  if (day.free === "skipped") return "Skipped, no request";
  if (!day.request) return "No request";
  const time = <At moment={day.request} day={day.date} />;
  return day.helps ? <>Request {time}</> : <>Request {time} would be skipped</>;
}

function DayRow({ day, open }: { day: Day; open: boolean }) {
  return <li><details open={open}>
    <summary><strong>{dateText(day.date)}</strong> <span>{outcome(day)}</span></summary>
    {day.hours && <p>Work <At moment={day.hours[0]} day={day.date} /> to <At moment={day.hours[1]} day={day.hours[0].date} /></p>}
    {day.note && <p><Why>{day.note}</Why></p>}
    {day.adjustments.map(text => <p key={text}>{text}</p>)}
    {!day.free && day.request && day.first_reset &&
      <p>The first limit would then reset around <At moment={day.first_reset} day={day.date} />. This is calculated, not reported.</p>}
    {!day.free && day.estimate && <>
      <Line name="Without a request" line={day.estimate.regular} day={day.date} />
      {day.request && <Line name="With the request" line={day.estimate.scheduled} day={day.date} />}
      {day.request && <p className="saved">Estimated savings: {duration(day.estimate.saved_minutes)} of waiting.</p>}
    </>}
  </details></li>;
}

/** What stands in the way of the next request, sorted by what the user can do. */
function Check({ check }: { check: NonNullable<PreviewV1["check"]> }) {
  const groups: [name: string, reasons: ExplanationV1[]][] = [
    ["Not possible with this app or subscription now", [check.permission ?? [], check.limitation].flat()],
    ["You can change this", check.changeable],
    ["Temporary, the app checks again by itself", check.temporary],
    ["Over for this workday", check.over],
  ];
  const found = groups.filter(([, reasons]) => reasons.length);
  return <>
    <h3>Dry run for <At moment={check.request} /></h3>
    <p>This compares what the app already knows with its rules. It sends nothing and runs no CLI.</p>
    {found.length ? found.map(([name, reasons]) => <div key={name}>
      <h4>{name}</h4>
      <ul>{reasons.map(why => <li key={why.reason}><Why>{why}</Why></li>)}</ul>
    </div>) : <p>Nothing stands in the way now. Everything is checked again just before the request.</p>}
  </>;
}

export function Preview({ preview, zone }: { preview: PreviewV1; zone: string }) {
  const { limits, days } = preview;
  return <div className="preview">
    <h3>Next workdays</h3>
    <p>Times are in {zone}. {preview.read_at ? <>They are based on limits read <Time at={preview.read_at} /> by this computer’s clock.</>
      : "No limits are known, so no request can be planned."}</p>
    {limits && <p className="blocked"><Why>{limits}</Why></p>}
    {preview.reset && <p>The current period resets <At moment={preview.reset} />, as reported.</p>}
    {days.some(day => day.estimate) && <p>Waiting times are estimates from the time you entered. No provider reported them.</p>}
    <ul className="days">{days.map((day, i) => <DayRow key={day.date} day={day} open={i === 0} />)}</ul>
    {preview.check && <Check check={preview.check} />}
  </div>;
}
