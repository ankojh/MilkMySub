import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const script = resolve("scripts/milk.sh");
const prompt = "-- Say \"hi\" to $HOME\nand `stop`";
let root, folder, log;

// A fake CLI writes down what it got. No real CLI can start.
beforeEach(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "milk-")));
  folder = join(root, "my project");
  log = join(root, "log");
  mkdirSync(join(root, "bin"));
  mkdirSync(folder);
  for (const cli of ["codex", "claude", "opencode"]) {
    const file = join(root, "bin", cli);
    writeFileSync(file, `#!/bin/sh
{ echo "$(basename "$0") $*"; pwd; echo "keys:$OPENAI_API_KEY$CODEX_API_KEY$ANTHROPIC_API_KEY$ANTHROPIC_AUTH_TOKEN"; cat; } > "$LOG"
[ -z "$FAKE_WORKTREE" ] || git worktree add -q --detach "$FAKE_WORKTREE"
exit "\${FAKE_EXIT:-0}"
`);
    chmodSync(file, 0o755);
  }
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function milk(args, options = {}) {
  const env = {
    PATH: [join(root, "bin"), "/usr/bin", "/bin"].join(delimiter), HOME: root, LOG: log,
    OPENAI_API_KEY: "a", CODEX_API_KEY: "b", ANTHROPIC_API_KEY: "c", ANTHROPIC_AUTH_TOKEN: "d", ...options.env,
  };
  return spawnSync(script, args, { encoding: "utf8", input: options.input ?? "", env });
}
const got = () => readFileSync(log, "utf8");

describe.skipIf(process.platform === "win32")("milk.sh", () => {
  it.each([
    ["codex", "codex exec --sandbox workspace-write --skip-git-repo-check -"],
    ["claude", "claude --print --permission-mode auto"],
    ["opencode", "opencode run --standalone --auto --model opencode-go/kimi-k3"],
  ])("gives %s the exact prompt, the folder and no API key", (cli, command) => {
    expect(milk([cli, folder, prompt]).status).toBe(0);
    expect(got()).toBe(`${command}\n${folder}\nkeys:\n${prompt}\n`);
  });

  it("reads a prompt from standard input and passes the model on", () => {
    expect(milk(["claude", folder, "-", "--model", "sonnet"], { input: prompt }).status).toBe(0);
    expect(got()).toBe(`claude --print --permission-mode auto --model sonnet\n${folder}\nkeys:\n${prompt}\n`);
  });

  it.each(["codex", "claude", "opencode"])("works in a new worktree of a repository with %s", cli => {
    const git = (...args) => execFileSync("git", ["-C", folder, "-c", "user.name=t", "-c", "user.email=t@example.com", ...args]);
    git("init", "-q");
    git("commit", "-q", "--allow-empty", "-m", "first");
    const result = milk([cli, folder, prompt]);
    expect(got().split("\n")[0]).toContain(" --worktree");
    expect(result.stderr).toBe("milk.sh: No new worktree is left.\n");
    // The long path changes how Git aligns the lines of the older ones.
    for (const name of ["a", "a much longer name than before"]) {
      const made = join(root, name);
      expect(milk([cli, folder, prompt], { env: { FAKE_WORKTREE: made } }).stderr).toBe(`milk.sh: New worktree: ${made}\n`);
    }
  });

  it("returns the exit code of the CLI", () => {
    expect(milk(["codex", folder, prompt], { env: { FAKE_EXIT: "7" } }).status).toBe(7);
  });

  it.each([
    ["another CLI", ["gemini", "."]],
    ["another provider in OpenCode", ["opencode", ".", "hi", "--model", "openai/gpt"]],
    ["an empty prompt", ["codex", ".", ""]],
    ["no time", ["codex", ".", "hi", "--minutes", "0"]],
    ["an option without a value", ["codex", ".", "hi", "--model"]],
    ["a missing folder", ["codex", "./missing", "hi"]],
  ])("refuses %s before it starts anything", (_, args) => {
    expect(milk(args).status).toBe(2);
    expect(got).toThrow();
  });
});
