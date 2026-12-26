import { NoCli, statusOf, Text, Untested, type Status } from "./checked";
import type { OpenCodeV1, ProblemV1 } from "./contracts";
import { checkOpenCode } from "./desktop";
import { Provider, type Connected } from "./Provider";

type Listed = NonNullable<Extract<OpenCodeV1["answer"], { read: unknown }>["read"]["limits_problem"]>;

function explain(problem: ProblemV1) {
  if (problem === "timeout") return "OpenCode took too long to answer. Try again.";
  if (problem === "cancelled") return "The check was stopped.";
  return "OpenCode answered in a way this app can’t read, or stopped before it answered.";
}

function Providers({ listed: { go, zen, others }, instead }: { listed: Listed; instead: string }) {
  const names = [go && "OpenCode Go", zen && "OpenCode Zen", ...others].filter(Boolean).join(", ");
  return <>
    <dl>
      <dt>Set up</dt><dd>{names}</dd>
      {go && <>
        <dt>Go subscription</dt><dd>Not reported. OpenCode can list Go without a subscription</dd>
        <dt>Go limits</dt><dd>Not available from the OpenCode CLI</dd>
        <dt>Use balance</dt><dd>OpenCode doesn’t report whether it’s on</dd>
      </>}
      <dt>Available</dt><dd>The list of providers only</dd>
    </dl>
    {go ? <>
      <Text>{`To see your plan and limits: ${instead}`}</Text>
      <p>Automatic starts stay off for Go. With Use balance on, a request past a limit costs money, and this app couldn’t tell.</p>
    </> : <p>OpenCode Go isn’t set up here, so there are no Go limits to show.</p>}
    {others.includes("OpenAI") && <p>If OpenAI is signed in with ChatGPT here, it can use the same allowance as Codex. This app reads that allowance only from Codex.</p>}
  </>;
}

function Result({ checked }: { checked: OpenCodeV1 }) {
  const { version, sign_in, limits, answer } = checked;
  if ("no_cli" in answer) return <NoCli name="OpenCode" install="it" reason={answer.no_cli} />;
  const note = <Untested name="OpenCode" checked={checked} />;
  if ("failed" in answer) return <>{note}<Text>{`${explain(answer.failed)} ${sign_in.instead}`}</Text></>;
  const listed = answer.read.limits_problem;
  return <>
    {note}
    <p>OpenCode {version ?? "(unknown version)"} is installed.</p>
    {listed ? <Providers listed={listed} instead={limits.instead} />
      : <Text>No provider is saved in OpenCode. To add one, run `opencode auth login` in a terminal, then check again.</Text>}
    <p>This app doesn’t see keys that are set only as environment variables.</p>
  </>;
}

function status(checked: OpenCodeV1): Status {
  return statusOf(checked, (_, listed) => !listed ? "signed_out" : listed.go ? "limited" : "no_subscription");
}

export function OpenCode({ connected }: Connected) {
  return <Provider id="open_code" name="OpenCode" connected={connected} status={status}
    about="Lists the providers saved in OpenCode. This sends no message and doesn’t open your keys."
    check={checkOpenCode}>{checked => <Result checked={checked} />}</Provider>;
}
