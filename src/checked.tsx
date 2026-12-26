import { useEffect, useRef, useState, type ReactNode } from "react";
import type { ClaudeV1, CodexV1, MeterV1, OpenCodeV1, SnapshotV1 } from "./contracts";

type Field<T> = { known: T } | { missing: string };
type Checked = CodexV1 | ClaudeV1 | OpenCodeV1;
type NoCliReason = Extract<Checked["answer"], { no_cli: unknown }>["no_cli"];
export const known = <T,>(field: Field<T>) => "known" in field ? field.known : undefined;

export const metersOf = (snapshot: SnapshotV1) =>
  known(snapshot.pools)?.flatMap(pool => known(pool.meters) ?? []) ?? [];

/** Text with commands in backticks. */
export function Text({ children }: { children: string }) {
  return <p>{children.split("`").map((part, i) => i % 2 ? <code key={i}>{part}</code> : part)}</p>;
}

export function Time({ at }: { at: string }) {
  return <time dateTime={at}>{new Date(at).toLocaleString(undefined,
    { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" })}</time>;
}

export function period(meter: MeterV1) {
  const seconds = known(meter.duration_seconds);
  if (seconds === undefined) return "Limit, length not reported";
  if (known(meter.period) === "weekly") return "Weekly limit";
  const [length, unit] = seconds % 86400 === 0 ? [seconds / 86400, "day"]
    : seconds % 3600 === 0 ? [seconds / 3600, "hour"] : [Math.round(seconds / 60), "minute"];
  return `${length}-${unit} limit`;
}

export function used(meter: MeterV1) {
  const usage = known(meter.reading)?.usage;
  return usage && "percentage" in usage ? `${usage.percentage.used}% used` : "Usage not available";
}

export function Limit({ meter }: { meter: MeterV1 }) {
  const reset = known(meter.reset_at);
  const scope = known(meter.scope);
  return <>
    <dt>{typeof scope === "object" && `${scope.model_group}: `}{period(meter)}</dt>
    <dd>{used(meter)}, {reset ? <>resets <Time at={reset} /></> : "reset time not reported"}</dd>
  </>;
}

export function NoCli({ name, install, reason }: { name: string; install: string; reason: NoCliReason }) {
  return <p>{reason === "missing" ? `${name} wasn’t found. Install ${install}, then check again.`
    : reason === "needs_confirmation" ? `${name} is installed in a folder this app doesn’t know, so it wasn’t run.`
    : reason === "unsafe_location" ? `${name} is in a folder that other programs can change, so it wasn’t run.`
    : reason.broken === "node_missing" ? `${name} needs Node.js, which wasn’t found. Install Node.js, then check again.`
    : `${name} is installed but can’t be run. Reinstall it, then check again.`}</p>;
}

export function Untested({ name, checked: { version, sign_in } }: { name: string; checked: Checked }) {
  if (sign_in.evidence !== "untested") return null;
  return <p><strong>{name} {version ?? "(unknown version)"}:</strong> {sign_in.reason}</p>;
}

/** One provider with its check button. `after` follows the result and can ask for a new check. */
export function Provider<T extends object>({ name, about, check, children, after }: {
  name: string;
  about: string;
  check: () => Promise<T>;
  children: (result: T) => ReactNode;
  after?: (result: T, again: () => void) => ReactNode;
}) {
  const [state, setState] = useState<T | "idle" | "busy" | "failed">("idle");
  const mounted = useRef(true);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  function start() {
    if (state === "busy") return;
    setState("busy");
    check().then(
      result => mounted.current && setState(result),
      () => mounted.current && setState("failed"),
    );
  }
  function again() {
    button.current?.focus();
    start();
  }
  return <section aria-label={name}>
    <h2>{name}</h2>
    <p>{about}</p>
    {/* Still focusable while busy, so keyboard users keep their place. */}
    <button ref={button} type="button" aria-disabled={state === "busy"} onClick={start}>Check {name}</button>
    <div role="status">
      {state === "busy" && <p>Checking {name}…</p>}
      {state === "failed" && <p>The check didn’t finish. Try again, or reopen MilkMySub.</p>}
      {typeof state === "object" && children(state)}
    </div>
    {typeof state === "object" && after?.(state, again)}
  </section>;
}
