import { useEffect, useState } from "react";
import type { SuggestionsV1 } from "./contracts";
import { readSuggestions } from "./desktop";
import { names } from "./names";
import { localTime } from "./Usage";
import { useHidden } from "./useHidden";

const Time = ({ at }: { at: string }) => <time dateTime={at}>{localTime(at)}</time>;

/** What else can be used while a limit is used up. The host decides that. `revision` is that of the readings. */
export function Suggestions({ revision, now }: { revision: number; now: number }) {
  const [found, setFound] = useState<SuggestionsV1 | null>(null);
  const { hidden, unsaved, toggle } = useHidden("suggestions");
  useEffect(() => {
    let active = true;
    // The last answer stays until the next one is here, or until it expires.
    readSuggestions().then(next => active && setFound(next), () => active && setFound(null));
    return () => { active = false; };
  }, [revision]);

  const current = ({ until }: { until: string }) => now < Date.parse(until);
  const waiting = found?.waiting.filter(current) ?? [];
  const available = found?.available.filter(current) ?? [];
  if (!waiting.length) return null;
  const resets = waiting.flatMap(({ provider, reset }) => reset ? [{ provider, reset }] : [])
    .sort((a, b) => Date.parse(a.reset) - Date.parse(b.reset));
  const list = (all: { provider: keyof typeof names }[]) => all.map(({ provider }) => names[provider]).join(", ");
  return <section className="subscription" aria-label="Suggestions">
    <div className="line">
      <h2>While you wait</h2>
      <button className="link" onClick={toggle} aria-label={(hidden ? "Show" : "Hide") + " suggestions"}>
        {hidden ? "Show" : "Hide"}
      </button>
    </div>
    {unsaved && <p role="alert">This choice couldn’t be saved for next time.</p>}
    <div hidden={hidden}>
      <p role="status">Limit used up: {list(waiting)}. {available.length ? `Confirmed capacity: ${list(available)}.`
        : "No other connected subscription has confirmed capacity."}</p>
      {available.map(({ provider, reserve, read_at, reset }) => <div key={provider} className="usage">
        <h3>{names[provider]}</h3>
        <p>Your subscription includes this use. {reserve > 0 ? `More than the reserve of ${reserve}% is left of every reported limit.`
          : "No reported limit is used up."}</p>
        <small>Last supplied <Time at={read_at} /> · {reset ? <>Next reset <Time at={reset} /></> : "Reset time not reported"}</small>
        <a href="#settings">{names[provider]} setup in Settings →</a>
      </div>)}
      {available.length > 0 && <p>Plans differ in size. This doesn’t show how much work you can do.</p>}
      <p>{!resets.length ? "The reset time isn’t confirmed."
        : <>Earliest confirmed reset that ends a wait: {names[resets[0].provider]}, <Time at={resets[0].reset} />.</>}</p>
    </div>
  </section>;
}
