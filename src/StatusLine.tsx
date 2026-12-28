import { useEffect, useRef, useState } from "react";
import { Text } from "./checked";
import type { RefusedV1, SetupV1 } from "./contracts";
import { changeStatusLine } from "./desktop";

type Change = "add" | "remove";

const reasons: Record<NonNullable<SetupV1["problem"]>, string> = {
  managed: "An administrator manages Claude Code’s status line or hooks on this computer, so this app doesn’t change it. Ask them to add the command below.",
  disabled: "`disableAllHooks` in Claude Code’s settings also turns off the status line. Remove it there first, then check again.",
  helper_missing: "This copy of MilkMySub came without its status line helper. Reinstall it, then check again.",
  linked: "Claude Code’s settings file is a link, so another tool may own it. Make the change there yourself.",
  read_only: "Claude Code’s settings file is read-only. Make the change yourself.",
  unreadable: "This app can’t read Claude Code’s settings file, so it doesn’t change it. Check the file for errors, or make the change yourself.",
  not_a_command: "Your status line isn’t a command, so this app doesn’t replace it. You can replace it yourself.",
  windows_shell: "On Windows, Claude Code runs the status line in Git Bash or PowerShell, and this command isn’t the same in both. Make the change yourself.",
};

const refusals: Record<RefusedV1, string> = {
  outdated: "Claude Code’s settings changed after this preview, so nothing was written. Check Claude Code again to see the new preview.",
  not_possible: "This change is no longer possible, so nothing was written. Check Claude Code again.",
  failed: "The settings file couldn’t be written. Check that your user account can write to it, then check Claude Code again.",
};

const Command = ({ text }: { text: string | null }) =>
  text === null ? <p>No status line</p> : <pre tabIndex={0}>{text}</pre>;

/** The same setting as it stands in the JSON file. */
const setting = (command: string) => `"statusLine": ${JSON.stringify({ type: "command", command }, null, 2)}`;

function Preview({ setup, change, cancel, changed }: {
  setup: SetupV1; change: Change; cancel: () => void; changed: () => void;
}) {
  const [state, setState] = useState<RefusedV1 | "ready" | "busy">("ready");
  const group = useRef<HTMLDivElement>(null);
  useEffect(() => group.current?.focus(), []);
  function confirm() {
    if (state === "busy") return;
    setState("busy");
    changeStatusLine(change, setup).then(changed, setState);
  }
  const refused = state !== "ready" && state !== "busy";
  return <div role="group" aria-label={change === "add" ? "Preview of the setup" : "Preview of the removal"}
    tabIndex={-1} ref={group}>
    <p>This changes only the status line in <code>{setup.file}</code></p>
    <h4>Now</h4>
    <Command text={setup.current} />
    <h4>After</h4>
    <Command text={change === "add" ? setup.with_helper : setup.without_helper} />
    {change === "add" ? <p>{setup.current === null ? "The helper shows nothing in Claude Code."
      : "Your own status line keeps its text."} The helper saves the two percentages, their reset times and when they
      arrived, on this computer only. It discards everything else that Claude Code sends it.</p>
      : <p>The limits that were kept are deleted too.</p>}
    {refused ? <p role="alert">{refusals[state]}</p>
      : <button type="button" aria-disabled={state === "busy"} onClick={confirm}>
        {change === "add" ? "Add to my settings" : "Remove from my settings"}</button>}
    <button type="button" className="quiet" onClick={cancel}>{refused ? "Close" : "Cancel"}</button>
  </div>;
}

/** What to do when the app doesn’t make the change itself. */
function ByHand({ setup }: { setup: SetupV1 }) {
  const { problem, with_helper, current, file } = setup;
  return <>
    {problem && <Text>{reasons[problem]}</Text>}
    {with_helper && problem !== "helper_missing" && problem !== "disabled" && <>
      <p>Status line for <code>{file}</code></p>
      <pre tabIndex={0}>{setting(with_helper)}</pre>
      {problem === "windows_shell" && <Text>{current === null
        ? "This is for Git Bash. For PowerShell, put `& ` in front of the command."
        : "This is for Git Bash. PowerShell can’t run it, so leave your status line as it is if Claude Code uses PowerShell."}</Text>}
    </>}
  </>;
}

/** Adds the helper to Claude Code’s status line or removes it, after a preview. */
export function StatusLine({ setup, offer, changed }: { setup: SetupV1; offer: boolean; changed: () => void }) {
  const [preview, setPreview] = useState<Change | null>(null);
  const { installed, can_add, can_remove, without_helper, file } = setup;
  const add = offer && (installed === "no" || installed === "elsewhere");
  const opened = useRef<Change | null>(null);
  const buttons = { add: useRef<HTMLButtonElement>(null), remove: useRef<HTMLButtonElement>(null) };
  useEffect(() => {
    if (!preview && opened.current) buttons[opened.current].current?.focus();
    opened.current = preview;
  }, [preview]);
  if (!add && installed === "no") return null;
  return <div role="group" aria-label="Status line">
    <h3>Status line</h3>
    {preview ? <Preview setup={setup} change={preview} cancel={() => setPreview(null)} changed={changed} /> : <>
      <p>{installed === "yes" ? "MilkMySub’s optional fallback helper is in your Claude Code status line."
        : installed === "elsewhere" ? "Your Claude Code status line has a helper from another copy of MilkMySub, or from before this one was moved."
        : installed === "by_hand" ? "MilkMySub’s helper is in a status line that this app doesn’t edit."
        : "Optional fallback: a small helper in your Claude Code status line can keep limits when direct reading isn’t available. You see the change before it’s made, and you can remove it here."}</p>
      {installed === "by_hand" && <p>To remove it, take <code>milkmysub-status-line</code> out of <code>{file}</code></p>}
      {add && (can_add ? <button ref={buttons.add} type="button" onClick={() => setPreview("add")}>
        {installed === "no" ? "Preview setup" : "Preview update"}</button> : <ByHand setup={setup} />)}
      {can_remove ? <button ref={buttons.remove} type="button" className="quiet" onClick={() => setPreview("remove")}>Preview removal</button>
        : (installed === "yes" || installed === "elsewhere") && <>
          {!add && setup.problem && <Text>{reasons[setup.problem]}</Text>}
          <p>To remove the helper, {without_helper === null ? <>delete <code>statusLine</code> from</> : "set this in"} <code>{file}</code></p>
          {without_helper !== null && <pre tabIndex={0}>{setting(without_helper)}</pre>}
        </>}
    </>}
  </div>;
}
