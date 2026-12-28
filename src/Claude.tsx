import { useEffect, useState } from "react";
import { known, Limit, metersOf, NoCli, statusOf, Text, Untested, type Status } from "./checked";
import type { ClaudeV1, MeterV1, ProblemV1, SetupV1, SnapshotV1 } from "./contracts";
import { checkClaude, readStatusLine } from "./desktop";
import { Provider, type Connected } from "./Provider";
import { StatusLine } from "./StatusLine";

const signIns: Record<string, string> = {
  subscription: "Claude subscription", api_key: "API key", bedrock: "Amazon Bedrock",
  signed_out: "Signed out",
};

const update = "To get new values, use Claude Code as you normally would. They come with its next answer.";

const missingLimits: Record<NonNullable<Extract<ClaudeV1["answer"], { read: unknown }>["read"]["limits_problem"]>, string> = {
  older_cli: "Update Claude Code to 2.1.358 or later to read limits directly, or set up the optional status line helper below.",
  unavailable: "Claude Code didn’t report usage limits. Check again, or open Settings > Usage in Claude.",
  waiting: "No limits yet. Start a new Claude Code session when you next need one. Limits come with its first answer. Sessions that are already open don’t count.",
  sign_in_changed: "Your Claude Code sign-in seems to have changed, so the earlier limits were deleted. New ones come with the first answer of a new Claude Code session.",
  sign_in_unclear: "Claude Code doesn’t report when this sign-in ends, so limits can’t be kept apart from those of another account. Update Claude Code, sign in again with `claude auth login`, then check again.",
  storage_failed: "MilkMySub can’t write to its data folder, so it can’t keep limits. Check that your user account can write there.",
};

function explain(problem: ProblemV1) {
  if (problem === "timeout") return "Claude Code took too long to answer. Try again.";
  if (problem === "cancelled") return "The check was stopped.";
  return "Claude Code answered in a way this app can’t read, or stopped before it answered.";
}

/** Why there are no limits to show. */
function noLimits(snapshot: SnapshotV1) {
  const auth = known(snapshot.auth);
  if (auth === "signed_out") return "You’re signed out of Claude Code. Run `claude auth login` in a terminal, then check again.";
  if (auth === "api_key") return "Claude Code uses an API key. Each request is billed, so there are no subscription limits.";
  return "Claude Code doesn’t use a Claude subscription sign-in, so there are no subscription limits.";
}

function Limits({ meters }: { meters: MeterV1[] }) {
  const missing = [["short", "5-hour"], ["weekly", "weekly"]]
    .filter(([name]) => !meters.some(meter => known(meter.period) === name)).map(([, label]) => label);
  const fromStatusLine = meters.some(meter => known(meter.source) === "status_line");
  return <>
    {missing.length > 0 && <p>Claude Code hasn’t supplied a {missing.join(" or ")} limit. That doesn’t mean a period has ended or hasn’t started.</p>}
    {fromStatusLine && <p>{update}</p>}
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
      {meters.map(meter => <Limit key={meter.id} meter={meter} age />)}
      <dt>Available</dt><dd>{!subscription ? "Sign-in only" : meters.length ? "Plan, limits and reset times" : "Sign-in and plan"}</dd>
    </dl>
    {!subscription ? <Text>{noLimits(snapshot)}</Text>
      : limits_problem ? <Text>{missingLimits[limits_problem]}</Text>
      : <Limits meters={meters} />}
  </>;
}

function usesSubscription({ answer }: ClaudeV1) {
  return "read" in answer && known(answer.read.snapshot.auth) === "subscription";
}

function status(checked: ClaudeV1): Status {
  return statusOf(checked, snapshot => {
    const auth = known(snapshot.auth);
    return auth === "signed_out" ? "signed_out" : auth !== "subscription" ? "no_subscription"
      : metersOf(snapshot).length ? "connected" : "limited";
  });
}

/** Keeps the removal at hand after a disconnect, because the helper stays until then. */
function Leftover() {
  const [setup, setSetup] = useState<SetupV1 | null>(null);
  const [looked, setLooked] = useState(0);
  useEffect(() => {
    let active = true;
    readStatusLine().then(value => active && setSetup(value), () => {});
    return () => { active = false; };
  }, [looked]);
  return setup && <StatusLine key={setup.shown} setup={setup} offer={false} changed={() => setLooked(looked + 1)} />;
}

export function Claude({ connected }: Connected) {
  return <Provider id="claude_code" name="Claude Code" connected={connected}
    about="Reads your sign-in, plan and usage limits from Claude Code on this computer. This sends no message."
    check={checkClaude} status={status} disconnected={<Leftover />}
    after={({ setup, ...checked }, again) =>
      <StatusLine key={setup.shown} setup={setup} offer={usesSubscription(checked)} changed={again} />}>
    {checked => <Result checked={checked} />}
  </Provider>;
}
