import type { ClaudeV1, CodexV1, MeterV1, OpenCodeV1, ProblemV1, SnapshotV1, UnusableV1 } from "./contracts";

type Field<T> = { known: T } | { missing: string };
type Checked = CodexV1 | ClaudeV1 | OpenCodeV1;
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

/** One limit. `age` also shows when it was supplied while it is still recent. */
export function Limit({ meter, age = false }: { meter: MeterV1; age?: boolean }) {
  const reset = known(meter.reset_at);
  const seen = known(meter.observed_at);
  const scope = known(meter.scope);
  const why = typeof meter.freshness === "object" && "stale" in meter.freshness ? meter.freshness.stale : null;
  const supplied = seen ? <>Last supplied <Time at={seen} /></> : "Last supplied at an unknown time";
  return <>
    <dt>{typeof scope === "object" && `${scope.model_group}: `}{period(meter)}</dt>
    <dd>{why === "expired" ? <><strong>Expired.</strong> It was {used(meter)}{reset && <> and reset <Time at={reset} /></>}</>
      : <>{used(meter)}, {reset ? <>resets <Time at={reset} /></> : "reset time not reported"}</>}
      {(age || why) && <small>{supplied}{why === "unverified" ? ", which is in the future. Check this computer’s clock."
        : why && why !== "expired" && ". It may have changed since."}</small>}</dd>
  </>;
}

/** Where a provider stands. Each has one next step for the user, or none. */
export type Status = "connected" | "limited" | "no_subscription" | "missing" | "node_missing" | "blocked" | "broken"
  | "incompatible" | "signed_out" | "expired" | "offline" | "busy" | "failed";

export const statusNames: Record<Status, string> = {
  connected: "Connected",
  limited: "Connected, limits not available",
  no_subscription: "Connected, no subscription limits",
  missing: "Not installed",
  node_missing: "Needs Node.js",
  blocked: "Needs your choice",
  broken: "Can’t run",
  incompatible: "Not compatible",
  signed_out: "Signed out",
  expired: "Sign-in expired",
  offline: "Offline",
  busy: "Paused by the provider",
  failed: "Check failed",
};

export function problemStatus(problem: ProblemV1): Status {
  if (typeof problem === "object") return "busy";
  if (problem === "expired_login") return "expired";
  if (problem === "incompatible_cli" || problem === "unsupported") return "incompatible";
  const unreachable = problem === "timeout" || problem === "unavailable_field";
  return problem === "offline" || (unreachable && !navigator.onLine) ? "offline" : "failed";
}

/** The status when there is nothing to read, else what `read` makes of the snapshot. */
export function statusOf<T extends Checked>({ answer }: T,
  read: (snapshot: SnapshotV1, problem: Extract<T["answer"], { read: unknown }>["read"]["limits_problem"]) => Status): Status {
  if ("failed" in answer) return problemStatus(answer.failed);
  if ("read" in answer) return read(answer.read.snapshot, answer.read.limits_problem);
  const reason = answer.no_cli;
  if (reason === "missing") return "missing";
  return typeof reason === "string" ? "blocked" : reason.broken === "node_missing" ? "node_missing" : "broken";
}

/** How long to wait, for a provider that is busy. */
export function wait(problem: Extract<ProblemV1, object>) {
  const minutes = Math.ceil((problem.throttled.retry_after?.secs ?? 60) / 60);
  return minutes <= 1 ? "a minute" : `${minutes} minutes`;
}

export function NoCli({ name, install, reason }: { name: string; install: string; reason: UnusableV1 }) {
  return <p>{reason === "missing" ? `${name} wasn’t found. Install ${install}, then check again.`
    : reason === "choice_missing" ? `The ${name} you chose is no longer there. Choose which one to use below.`
    : reason === "needs_confirmation" ? `${name} is installed in a folder this app doesn’t know, so it wasn’t run. Confirm it below if you installed it there.`
    : reason === "unsafe_location" ? `${name} is in a folder that other programs can change, so it wasn’t run. Choose another one below.`
    : reason.broken === "node_missing" ? `${name} needs Node.js, which wasn’t found. Install Node.js, then check again.`
    : `${name} is installed but can’t be run. Reinstall it, then check again.`}</p>;
}

export function Untested({ name, checked: { version, sign_in } }: { name: string; checked: Checked }) {
  if (sign_in.evidence !== "untested") return null;
  return <p><strong>{name} {version ?? "(unknown version)"}:</strong> {sign_in.reason}</p>;
}
