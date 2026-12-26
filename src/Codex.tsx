import { useEffect, useRef, useState } from "react";
import type { CheckedV1, MeterV1, ProblemV1, SnapshotV1 } from "./contracts";
import { checkCodex } from "./desktop";

type Field<T> = { known: T } | { missing: string };
const known = <T,>(field: Field<T>) => "known" in field ? field.known : undefined;

const problems: Record<Extract<ProblemV1, string>, string> = {
  expired_login: "Your Codex sign-in has expired. Run `codex login` in a terminal, then check again.",
  permission_denied: "Codex isn’t allowed to read this. Check your sign-in with `codex login status`.",
  incompatible_cli: "Codex answered in a way this app can’t read, or stopped before it answered.",
  timeout: "Codex took too long to answer. Check your connection, then try again.",
  unavailable_field: "Codex couldn’t get this from OpenAI. Check your connection and sign-in, then try again.",
  unsupported: "Codex doesn’t report this.",
  account_changed: "The account changed during the check. Try again.",
  cancelled: "The check was stopped.",
  offline: "Codex couldn’t reach OpenAI. Check your connection, then try again.",
};
const explain = (problem: ProblemV1) => typeof problem === "string" ? problems[problem]
  : "Codex is busy. Wait a minute, then check again.";

const signIns: Record<string, string> = {
  chat_gpt: "ChatGPT", api_key: "API key", bedrock: "Amazon Bedrock", signed_out: "Signed out",
};

/** Text with commands in backticks. */
function Text({ children }: { children: string }) {
  return <p>{children.split("`").map((part, i) => i % 2 ? <code key={i}>{part}</code> : part)}</p>;
}

function period(meter: MeterV1) {
  const seconds = known(meter.duration_seconds);
  if (seconds === undefined) return "Limit, length not reported";
  if (known(meter.period) === "weekly") return "Weekly limit";
  const [length, unit] = seconds % 86400 === 0 ? [seconds / 86400, "day"]
    : seconds % 3600 === 0 ? [seconds / 3600, "hour"] : [Math.round(seconds / 60), "minute"];
  return `${length}-${unit} limit`;
}

function Limit({ meter }: { meter: MeterV1 }) {
  const usage = known(meter.reading)?.usage;
  const used = usage && "percentage" in usage ? `${usage.percentage.used}% used` : "Usage not available";
  const reset = known(meter.reset_at);
  const scope = known(meter.scope);
  return <>
    <dt>{typeof scope === "object" && `${scope.model_group}: `}{period(meter)}</dt>
    <dd>{used}, {reset ? <>resets <time dateTime={reset}>{new Date(reset).toLocaleString(undefined,
      { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" })}</time></>
      : "reset time not reported"}</dd>
  </>;
}

/** Why there are no limits to show. */
function noLimits(snapshot: SnapshotV1, problem: ProblemV1 | null, instead: string) {
  const auth = known(snapshot.auth);
  if (auth === "signed_out") return "You’re signed out of Codex. Run `codex login` in a terminal, then check again.";
  if (auth === "api_key") return "Codex uses an API key. Each request is billed, so there are no subscription limits.";
  if (auth !== "chat_gpt") return "Codex doesn’t use a ChatGPT subscription, so there are no subscription limits.";
  return `${problem ? explain(problem) : "Codex reported no limits for this account."} ${instead}`;
}

function Result({ checked: { version, sign_in, limits, answer } }: { checked: CheckedV1 }) {
  if ("no_cli" in answer) {
    return <p>{answer.no_cli === "missing" ? "Codex wasn’t found. Install the Codex CLI, then check again."
      : answer.no_cli === "needs_confirmation" ? "Codex is installed in a folder this app doesn’t know, so it wasn’t run."
      : answer.no_cli === "unsafe_location" ? "Codex is in a folder that other programs can change, so it wasn’t run."
      : answer.no_cli.broken === "node_missing" ? "Codex needs Node.js, which wasn’t found. Install Node.js, then check again."
      : "Codex is installed but can’t be run. Reinstall it, then check again."}</p>;
  }
  const note = sign_in.evidence === "untested" &&
    <p><strong>Codex {version ?? "(unknown version)"}:</strong> {sign_in.reason}</p>;
  if ("failed" in answer) return <>{note}<Text>{`${explain(answer.failed)} ${sign_in.instead}`}</Text></>;
  const { snapshot, limits_problem } = answer.read;
  const meters = known(snapshot.pools)?.flatMap(pool => known(pool.meters) ?? []) ?? [];
  const chatGpt = known(snapshot.auth) === "chat_gpt";
  return <>
    {note}
    <dl>
      <dt>Sign-in</dt><dd>{signIns[known(snapshot.auth) ?? ""] ?? "Other"}</dd>
      {chatGpt && <><dt>Account</dt><dd>{known(snapshot.label) ?? "Not reported"}</dd>
        <dt>Plan</dt><dd>{known(snapshot.plan) ?? "Not reported"}</dd></>}
      {meters.map(meter => <Limit key={meter.id} meter={meter} />)}
    </dl>
    {!meters.length && <Text>{noLimits(snapshot, limits_problem, limits.instead)}</Text>}
  </>;
}

export function Codex() {
  const [state, setState] = useState<CheckedV1 | "idle" | "busy" | "failed">("idle");
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  function check() {
    if (state === "busy") return;
    setState("busy");
    checkCodex().then(
      checked => mounted.current && setState(checked),
      () => mounted.current && setState("failed"),
    );
  }
  return <section aria-labelledby="codex">
    <h2 id="codex">Codex</h2>
    <p>Reads your plan and limits with your existing Codex sign-in. This sends no message.</p>
    {/* Still focusable while busy, so keyboard users keep their place. */}
    <button type="button" aria-disabled={state === "busy"} onClick={check}>Check Codex</button>
    <div role="status">
      {state === "busy" && <p>Checking Codex…</p>}
      {state === "failed" && <p>The check didn’t finish. Try again, or reopen MilkMySub.</p>}
      {typeof state === "object" && <Result checked={state} />}
    </div>
  </section>;
}
