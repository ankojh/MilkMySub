// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import payloads from "../fixtures/claude-account-v1.json";
import recorded from "../fixtures/claude-status-line-v1.json";
import { Claude } from "./Claude";
import { refusedV1, setupV1 } from "./contracts";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, TauriEvent: {} }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ listen: async () => () => {} }) }));

afterEach(() => {
  cleanup();
  vi.mocked(invoke).mockReset();
});

const { setup } = recorded;
const added = { ...setup, installed: "yes", current: setup.with_helper, with_helper: null, without_helper: "my-line",
  can_add: false, can_remove: true, shown: "00000000-0000-0000-0000-000000000002" };

/** Shows the result of the first check. `change` answers the change of the settings. */
async function check(account: unknown, line: unknown = added, change: () => Promise<unknown> = async () => added) {
  vi.mocked(invoke).mockImplementation(async cmd =>
    cmd === "claude_account" ? account : cmd === "claude_status_line" ? line : change());
  const user = userEvent.setup();
  render(<Claude connected={null} />);
  await vi.waitFor(() => expect(screen.getByRole("status").textContent).not.toMatch(/Checking/));
  return { user, status: screen.getByTestId("result") };
}

const text = () => document.body.textContent;
const commands = () => vi.mocked(invoke).mock.calls.map(([cmd]) => cmd);

it.each([
  ["short_and_weekly", [/Planpro/, /credits.*doesn’t report/, /5-hour limit23.5% used, resets.*Last supplied/,
    /Weekly limit41.2% used, resets/, /doesn’t say which account/], [/Expired/, /hasn’t supplied/]],
  ["plan_unknown", [/PlanNot reported/, /5-hour limit23.5% used/, /Weekly limit41.2% used/], [/Planpro/]],
  ["weekly_only", [/Weekly limit41.2%/, /hasn’t supplied a 5-hour limit. That doesn’t mean a period has ended/, /as you normally would/], []],
  ["expired", [/5-hour limitExpired. It was 23.5% used and reset/, /Weekly limit41.2% used.*may have changed since/, /as you normally would/], []],
  ["waiting", [/new Claude Code session.*already open don’t count/], [/% used/]],
  ["sign_in_changed", [/sign-in seems to have changed, so the earlier limits were deleted/], [/% used/]],
  ["sign_in_unclear", [/claude auth login/], [/% used/]],
  ["unavailable", [/didn’t report usage limits/], [/% used/]],
  ["older_cli", [/Update Claude Code to 2\.1\.358/], [/% used/]],
  ["signed_out", [/signed out of Claude Code.*claude auth login/], [/% used/, /Plan/]],
  ["api_key", [/API key. Each request is billed/], [/% used/, /signed out/]],
  ["untested", [/9\.9\.9.*Not tested with this version/, /23.5% used/], []],
  ["unreadable", [/can’t read.*claude auth status/], [/% used/]],
] as const)("shows %s", async (name, present, absent) => {
  const { status } = await check(payloads[name]);
  for (const part of present) expect(status.textContent).toMatch(part);
  for (const part of absent) expect(status.textContent).not.toMatch(part);
  // Nothing offers to start a period.
  for (const button of screen.getAllByRole("button")) {
    expect(button.textContent).toMatch(/^(Check|Disconnect|Get|Choose which|Preview removal)/);
  }
});

it("accepts every value that the host can send", () => {
  for (const installed of recorded.installed) setupV1.parse({ ...setup, installed });
  for (const problem of recorded.problems) setupV1.parse({ ...setup, problem });
  recorded.refused.forEach(value => refusedV1.parse(value));
});

it("adds the helper only after a preview and a confirmation", async () => {
  const { user } = await check(payloads.unavailable, setup);
  await user.click(screen.getByRole("button", { name: "Preview setup" }));
  const preview = screen.getByRole("group", { name: "Preview of the setup" });
  expect(document.activeElement).toBe(preview);
  expect(preview.textContent).toMatch(/\.claude\/settings\.json.*Nowmy-lineAfterhelper; my-line.*keeps its text/);

  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Preview setup" }));
  expect(commands()).toEqual(["claude_account", "claude_status_line"]);

  await user.keyboard("{Enter}");
  await user.click(screen.getByRole("button", { name: "Add to my settings" }));
  expect(invoke).toHaveBeenCalledWith("change_claude_status_line", { change: "add", shown: setup.shown });
  // The new state comes from a new check.
  await vi.waitFor(() => expect(commands()).toEqual(["claude_account", "claude_status_line",
    "change_claude_status_line", "claude_account", "claude_status_line"]));
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Check Claude Code" }));
});

it("removes the helper after a preview, whatever the sign-in", async () => {
  const { user } = await check(payloads.signed_out);
  await user.click(screen.getByRole("button", { name: "Preview removal" }));
  expect(text()).toMatch(/Nowhelper; my-lineAftermy-line/);
  await user.click(screen.getByRole("button", { name: "Remove from my settings" }));
  expect(invoke).toHaveBeenCalledWith("change_claude_status_line", { change: "remove", shown: added.shown });
});

it.each([
  ["outdated", /settings changed after this preview, so nothing was written/],
  ["failed", /couldn’t be written/],
  [Error("host"), /couldn’t be written/],
])("explains a change refused with %s", async (reason, expected) => {
  const { user } = await check(payloads.unavailable, setup, async () => { throw reason; });
  await user.click(screen.getByRole("button", { name: "Preview setup" }));
  await user.click(screen.getByRole("button", { name: "Add to my settings" }));
  expect((await screen.findByRole("alert")).textContent).toMatch(expected);
  expect(screen.queryByRole("button", { name: "Add to my settings" })).toBeNull();
});

it.each([
  ["managed", /administrator/, true],
  ["linked", /another tool may own it/, true],
  ["read_only", /read-only/, true],
  ["unreadable", /can’t read/, true],
  ["not_a_command", /isn’t a command/, true],
  ["windows_shell", /Git Bash. PowerShell can’t run it/, true],
  ["disabled", /disableAllHooks/, false],
  ["helper_missing", /Reinstall/, false],
])("shows how to set it up by hand when %s", async (problem, reason, shown) => {
  await check(payloads.unavailable, { ...setup, problem, can_add: false });
  expect(text()).toMatch(reason);
  expect(screen.queryByRole("button", { name: /Preview/ })).toBeNull();
  expect(text()?.includes('"command": "helper; my-line"')).toBe(shown);
});

it("explains removal from a file that it doesn’t edit", async () => {
  await check(payloads.waiting, { ...added, installed: "by_hand", can_remove: false });
  expect(text()).toMatch(/To remove it, take milkmysub-status-line out of/);
});

it("explains removal from a file that it can’t write", async () => {
  await check(payloads.waiting, { ...added, problem: "read_only", can_remove: false });
  expect(text()).toMatch(/read-only.*set this in.*"command": "my-line"/s);
});

it("offers no setup without a subscription", async () => {
  await check(payloads.api_key, setup);
  expect(text()).not.toMatch(/Status line/);
});

it("still offers the removal while disconnected, and runs no CLI for it", async () => {
  vi.mocked(invoke).mockImplementation(async cmd => cmd === "claude_status_line" ? added : null);
  render(<Claude connected={false} />);
  await screen.findByRole("button", { name: "Preview removal" });
  screen.getByRole("button", { name: "Connect Claude Code" });
  expect(new Set(commands())).toEqual(new Set(["claude_status_line"]));
});
