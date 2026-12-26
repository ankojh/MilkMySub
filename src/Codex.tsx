import { known, Limit, metersOf, NoCli, problemStatus, statusOf, Text, Untested, wait, type Status } from "./checked";
import { Provider, type Connected } from "./Provider";
import type { CodexV1, ProblemV1, SnapshotV1 } from "./contracts";
import { checkCodex } from "./desktop";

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
  not_a_subscription: "Codex isn’t set up to use your ChatGPT plan.",
};
const explain = (problem: ProblemV1) => typeof problem === "string" ? problems[problem]
  : `Codex is busy. Wait ${wait(problem)}, then check again.`;

const signIns: Record<string, string> = {
  chat_gpt: "ChatGPT", api_key: "API key", bedrock: "Amazon Bedrock", signed_out: "Signed out",
};

/** Why there are no limits to show. */
function noLimits(snapshot: SnapshotV1, problem: ProblemV1 | null, instead: string) {
  const auth = known(snapshot.auth);
  if (auth === "signed_out") return "You’re signed out of Codex. Run `codex login` in a terminal, then check again.";
  if (auth === "api_key") return "Codex uses an API key. Each request is billed, so there are no subscription limits.";
  if (auth !== "chat_gpt") return "Codex doesn’t use a ChatGPT subscription, so there are no subscription limits.";
  return `${problem ? explain(problem) : "Codex reported no limits for this account."} ${instead}`;
}

function Result({ checked }: { checked: CodexV1 }) {
  const { sign_in, limits, answer } = checked;
  if ("no_cli" in answer) return <NoCli name="Codex" install="the Codex CLI" reason={answer.no_cli} />;
  const note = <Untested name="Codex" checked={checked} />;
  if ("failed" in answer) return <>{note}<Text>{`${explain(answer.failed)} ${sign_in.instead}`}</Text></>;
  const { snapshot, limits_problem } = answer.read;
  const meters = metersOf(snapshot);
  const chatGpt = known(snapshot.auth) === "chat_gpt";
  return <>
    {note}
    <dl>
      <dt>Sign-in</dt><dd>{signIns[known(snapshot.auth) ?? ""] ?? "Other"}</dd>
      {chatGpt && <><dt>Account</dt><dd>{known(snapshot.label) ?? "Not reported"}</dd>
        <dt>Plan</dt><dd>{known(snapshot.plan) ?? "Not reported"}</dd></>}
      {meters.map(meter => <Limit key={meter.id} meter={meter} />)}
      <dt>Available</dt><dd>{!chatGpt ? "Sign-in only" : meters.length ? "Plan, limits and reset times" : "Account and plan"}</dd>
    </dl>
    {!meters.length && <Text>{noLimits(snapshot, limits_problem, limits.instead)}</Text>}
  </>;
}

function status(checked: CodexV1): Status {
  return statusOf(checked, (snapshot, problem) => {
    const auth = known(snapshot.auth);
    if (auth === "signed_out") return "signed_out";
    if (auth !== "chat_gpt") return "no_subscription";
    if (metersOf(snapshot).length) return "connected";
    const why = problem && problemStatus(problem);
    return why === "expired" || why === "offline" || why === "busy" ? why : "limited";
  });
}

export function Codex({ connected }: Connected) {
  return <Provider id="codex" name="Codex" connected={connected} status={status}
    about="Reads your plan and limits with your existing Codex sign-in. This sends no message."
    check={checkCodex}>{checked => <Result checked={checked} />}</Provider>;
}
