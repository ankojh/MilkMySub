import type { ReactNode } from "react";
import { known, Limit, metersOf } from "./checked";
import type { ProviderIdV1 } from "./contracts";
import { signedIn, useSubscriptions, type Subscription } from "./useSubscriptions";

const names: Record<ProviderIdV1, string> = { codex: "Codex", claude_code: "Claude Code", open_code: "OpenCode" };

function Card({ value }: { value: Subscription }) {
  const { provider, snapshot, problem, passive } = value;
  const meters = snapshot ? metersOf(snapshot) : [];
  const plan = snapshot && known(snapshot.plan);
  const label = snapshot && known(snapshot.label);
  return <section aria-label={names[provider]}>
    <h2>{names[provider]}</h2>
    {!snapshot ? <p>{problem ? "It couldn’t be read. Settings shows what to do." : "Reading…"}</p>
      : !signedIn(value) ? <p>Signed out</p> : <>
        {(label || plan || meters.length > 0) && <dl>
          {label && <><dt>Account</dt><dd>{label}</dd></>}
          {plan && <><dt>Plan</dt><dd>{plan}</dd></>}
          {meters.map(meter => <Limit key={meter.id} meter={meter} age={passive} />)}
        </dl>}
        {!meters.length && <p>No limits are available. Settings shows why.</p>}
        {problem && <p>The last reading didn’t work. Settings shows what to do.</p>}
      </>}
  </section>;
}

/** The connected subscriptions, or `empty`. */
export function Overview({ empty }: { empty: ReactNode }) {
  const subscriptions = useSubscriptions();
  if (!subscriptions.length) return empty;
  return <>
    {subscriptions.map(value => <Card key={value.provider} value={value} />)}
    <p className="more"><a href="#settings">Provider settings →</a></p>
  </>;
}
