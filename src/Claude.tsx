import { known, metersOf, NoCli, period, Provider, Text, Time, Untested, used } from "./checked";
import type { ClaudeV1, MeterV1, ProblemV1, SnapshotV1 } from "./contracts";
import { checkClaude } from "./desktop";
import { StatusLine } from "./StatusLine";

const signIns: Record<string, string> = {
  subscription: "Claude subscription", api_key: "API key", bedrock: "Amazon Bedrock", gateway: "Gateway",
  signed_out: "Signed out",
};

const update = "To get new values, use Claude Code as you normally would. They come with its next answer.";

const missingLimits: Record<NonNullable<Extract<ClaudeV1["answer"], { read: unknown }>["read"]["limits_problem"]>, string> = {
  not_set_up: "Claude Code passes its limits only to a status line, and that isn’t set up yet.",
  waiting: "No limits yet. Start a new Claude Code session when you next need one. Limits come with its first answer. Sessions that are already open don’t count.",
  sign_in_changed: "Your Claude Code sign-in changed, so the earlier limits were deleted. New ones come with the first answer of a new Claude Code session.",
  sign_in_unclear: "Claude Code doesn’t report when this sign-in ends, so limits can’t be kept apart from those of another account. Update Claude Code, sign in again with `claude auth login`, then check again.",
  storage_failed: "MilkMySub can’t write to its data folder, so it can’t keep limits. Check that your user account can write there.",
};

function explain(problem: ProblemV1) {
  if (problem === "timeout") return "Claude Code took too long to answer. Try again.";
  if (problem === "cancelled") return "The check was stopped.";
  return "Claude Code answered in a way this app can’t read, or stopped before it answered.";
}

/** A limit with its age, because only a session brings new values. */
function Observed({ meter }: { meter: MeterV1 }) {
  const reset = known(meter.reset_at);
  const seen = known(meter.observed_at);
  const why = typeof meter.freshness === "object" && "stale" in meter.freshness ? meter.freshness.stale : null;
  const supplied = seen ? <>supplied <Time at={seen} /></> : "supply time not known";
  return <>
    <dt>{period(meter)}</dt>
    <dd>{why === "expired" ? <><strong>Expired.</strong> It was {used(meter)} and reset {reset && <Time at={reset} />}</>
      : <>{used(meter)}, resets {reset && <Time at={reset} />}</>}
      <small>{why === "expired" || why === null ? <>Last {supplied}</>
        : why === "unverified" ? <>Last {supplied}, which is in the future. Check this computer’s clock.</>
        : <>Last {supplied}. It may have changed since.</>}</small></dd>
  </>;
}

/** Why there are no limits to show. */
function noLimits(snapshot: SnapshotV1) {
  const auth = known(snapshot.auth);
  if (auth === "signed_out") return "You’re signed out of Claude Code. Run `claude auth login` in a terminal, then check again.";
  if (auth === "api_key") return "Claude Code uses an API key. Each request is billed, so there are no subscription limits.";
  if (auth === "gateway") return "Claude Code uses a gateway. This app can’t read its limits.";
  return "Claude Code doesn’t use a Claude subscription sign-in, so there are no subscription limits.";
}

function Limits({ meters }: { meters: MeterV1[] }) {
  const missing = [["short", "5-hour"], ["weekly", "weekly"]]
    .filter(([name]) => !meters.some(meter => known(meter.period) === name)).map(([, label]) => label);
  return <>
    {missing.length > 0 && <p>Claude Code hasn’t supplied a {missing.join(" or ")} limit. That doesn’t mean a period has ended or hasn’t started.</p>}
    <p>{update}</p>
    <p>These values come from Claude Code on this computer. It doesn’t say which account they belong to, so they are deleted when your sign-in changes.</p>
  </>;
}

function Result({ checked }: { checked: ClaudeV1 }) {
  const { sign_in, answer } = checked;
  if ("no_cli" in answer) return <NoCli name="Claude Code" install="it" reason={answer.no_cli} />;
  const note = <Untested name="Claude Code" checked={checked} />;
  if ("failed" in answer) return <>{note}<Text>{`${explain(answer.failed)} ${sign_in.instead}`}</Text></>;
  const { snapshot, limits_problem } = answer.read;
  const meters = metersOf(snapshot);
  const subscription = known(snapshot.auth) === "subscription";
  return <>
    {note}
    <dl>
      <dt>Sign-in</dt><dd>{signIns[known(snapshot.auth) ?? ""] ?? "Other"}</dd>
      {subscription && <><dt>Plan</dt><dd>{known(snapshot.plan) ?? "Not reported"}</dd>
        <dt>Usage credits</dt><dd>Claude Code doesn’t report whether they’re on</dd></>}
      {meters.map(meter => <Observed key={meter.id} meter={meter} />)}
    </dl>
    {!subscription ? <Text>{noLimits(snapshot)}</Text>
      : limits_problem ? <Text>{missingLimits[limits_problem]}</Text>
      : <Limits meters={meters} />}
  </>;
}

function usesSubscription({ answer }: ClaudeV1) {
  return "read" in answer && known(answer.read.snapshot.auth) === "subscription";
}

export function Claude() {
  return <Provider name="Claude Code"
    about="Reads your sign-in, and limits that Claude Code last supplied on this computer. This sends no message."
    check={checkClaude}
    after={({ checked, setup }, again) =>
      <StatusLine key={setup.shown} setup={setup} offer={usesSubscription(checked)} changed={again} />}>
    {({ checked }) => <Result checked={checked} />}
  </Provider>;
}
