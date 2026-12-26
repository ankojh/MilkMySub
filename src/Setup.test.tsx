// @vitest-environment jsdom
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import claude from "../fixtures/claude-account-v1.json";
import line from "../fixtures/claude-status-line-v1.json";
import codex from "../fixtures/codex-account-v1.json";
import openCode from "../fixtures/opencode-account-v1.json";
import { App } from "./App";

const events = vi.hoisted(() => ({
  focus: new Set<() => void>(),
  subscriptions: new Set<(event: { payload: unknown }) => void>(),
}));
function on<T>(set: Set<T>) {
  return async (_: string, handler: T) => {
    set.add(handler);
    return () => set.delete(handler);
  };
}
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: on(events.subscriptions), TauriEvent: {} }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ listen: on(events.focus) }) }));

type Answers = Record<string, (args: Record<string, unknown>) => unknown>;
const { sign_in, limits } = codex.untested;
const none = (reason: unknown) => () => ({ version: null, sign_in, limits, answer: { no_cli: reason } });
const failed = (problem: unknown) => () => ({ version: "1.0.0", sign_in, limits, answer: { failed: problem } });
const undecided = (finished = false, connected: boolean | null = null) => () => ({
  finished, connections: ["codex", "claude_code", "open_code"].map(provider => ({ provider, connected })),
});

const clean: Answers = {
  app_version: () => "1.2.3",
  storage_status: () => null,
  setup_state: undecided(),
  finish_setup: () => ({ saved: true }),
  disconnect_provider: () => ({ saved: true }),
  provider_installations: () => [],
  subscriptions: () => ({ version: "v1", revision: 0, subscriptions: [] }),
  codex_account: none("missing"),
  claude_account: none("missing"),
  claude_status_line: () => line.setup,
  open_code_account: none("missing"),
  open_install_page: () => null,
};
const answers: Answers = {};

function launch(changes: Answers = {}) {
  Object.assign(answers, clean, changes);
  vi.mocked(invoke).mockImplementation(async (cmd, args) => answers[cmd]((args ?? {}) as Record<string, unknown>));
  render(<App />);
  return userEvent.setup();
}

const card = (name: string) => within(screen.getByRole("region", { name }));
const status = (name: string) => card(name).getByRole("status").textContent;
const shows = (name: string, text: string) => vi.waitFor(() => expect(status(name)).toBe(text));
const ran = (cmd: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === cmd).length;
const focus = () => act(async () => { events.focus.forEach(handler => handler()); });
const button = (name: string | RegExp) => screen.getByRole("button", { name });

const snapshotOf = (checked: { answer: object }) =>
  (checked.answer as { read: { snapshot: unknown } }).read.snapshot;
/** What the host publishes after a check. */
const publish = (revision: number, ...list: [string, unknown][]) => act(async () => {
  const subscriptions = list.map(([provider, snapshot]) =>
    ({ provider, snapshot, problem: null, held: [], passive: false }));
  events.subscriptions.forEach(handler => handler({ payload: { version: "v1", revision, subscriptions } }));
});

/** Presses Tab until the button has the focus, as a keyboard user does. */
async function tabTo(user: ReturnType<typeof userEvent.setup>, name: string) {
  for (let step = 0; step < 40; step++) {
    await user.tab();
    if (document.activeElement === screen.queryByRole("button", { name })) return;
  }
  throw Error(`${name} is out of reach`);
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.mocked(invoke).mockReset();
  events.focus.clear();
  events.subscriptions.clear();
  history.replaceState(null, "", "/");
});

it("lets a clean computer install a CLI, or skip setup", async () => {
  const user = launch();
  for (const name of ["Codex", "Claude Code", "OpenCode"]) await shows(name, "Not installed");
  expect(document.body.textContent).toMatch(/sends no message and never asks for a password or key/);
  expect(document.body.textContent).toMatch(/Automatic starts are off/);
  expect(screen.queryByRole("textbox")).toBeNull();
  await user.click(button("Get Codex"));
  expect(invoke).toHaveBeenCalledWith("open_install_page", { page: "codex" });

  // Installed meanwhile: coming back is enough.
  answers.codex_account = () => codex.short_and_weekly;
  await focus();
  await shows("Codex", "Connected");

  await user.click(button("Skip for now"));
  expect(invoke).toHaveBeenCalledWith("finish_setup");
  expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1, name: "Overview" }));
  await screen.findByRole("heading", { name: "No subscriptions connected" });
});

it("shows the address when the browser doesn’t open", async () => {
  const user = launch({ codex_account: none({ broken: "node_missing" }),
    open_install_page: () => { throw "https://nodejs.org/en/download"; } });
  await shows("Codex", "Needs Node.js");
  await user.click(button("Get Node.js"));
  expect((await screen.findByRole("alert")).textContent).toMatch("https://nodejs.org/en/download");
});

it("connects two active CLIs without waiting for the slow one", async () => {
  let slow = (_: unknown) => {};
  const user = launch({
    codex_account: () => codex.short_and_weekly,
    claude_account: () => new Promise(resolve => { slow = resolve; }),
  });
  await shows("Codex", "Connected");
  expect(status("Claude Code")).toBe("Checking Claude Code…");
  expect(card("Codex").getByTestId("result").textContent).toMatch(/Planplus.*AvailablePlan, limits and reset times/);
  await publish(1, ["codex", snapshotOf(codex.short_and_weekly)]);
  button("Go to Overview");
  await act(async () => slow(claude.short_and_weekly));
  await shows("Claude Code", "Connected");
  await publish(2, ["codex", snapshotOf(codex.short_and_weekly)], ["claude_code", snapshotOf(claude.short_and_weekly)]);

  answers.subscriptions = () => ({ version: "v1", revision: 2, subscriptions: [codex, claude].map(({ short_and_weekly }, i) => ({
    provider: ["codex", "claude_code"][i], snapshot: snapshotOf(short_and_weekly), problem: null, held: [], passive: i === 1,
  })) });
  await user.click(button("Go to Overview"));
  await screen.findByRole("region", { name: "Codex" });
  expect(card("Codex").getByText("plus")).toBeDefined();
  expect(card("Claude Code").getAllByText(/23.5% used/)).toHaveLength(1);
  expect(card("Claude Code").getAllByText(/Last supplied/)).toHaveLength(2);
  expect(screen.queryByRole("button", { name: /Check/ })).toBeNull();
});

it.each([
  ["an expired login", failed("expired_login"), "Sign-in expired", /codex login/],
  ["a signed-out CLI", () => codex.signed_out, "Signed out", /codex login/],
  ["a removed executable", none("choice_missing"), "Needs your choice", /no longer there/],
  ["an incompatible CLI", failed("incompatible_cli"), "Not compatible", /can’t read/],
  ["an offline computer", failed("offline"), "Offline", /./],
  ["a busy provider", failed({ throttled: { retry_after: { secs: 601, nanos: 0 } } }), "Paused by the provider", /Wait 11 minutes/],
] as const)("finishes setup with %s", async (_, answer, label, text) => {
  const user = launch({ codex_account: answer });
  await shows("Codex", label);
  expect(card("Codex").getByTestId("result").textContent).toMatch(text);
  await user.click(button("Skip for now"));
  await screen.findByRole("heading", { name: "No subscriptions connected" });
});

it("takes an unreachable provider for offline only without a network", async () => {
  const online = vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
  launch({ codex_account: failed("timeout") });
  await shows("Codex", "Offline");
  online.mockReturnValue(true);
  answers.codex_account = () => codex.short_and_weekly;
  await act(async () => { window.dispatchEvent(new Event("online")); });
  await shows("Codex", "Connected");
});

it("says when a provider can be read again", async () => {
  launch({ codex_account: () => { throw { again_at: "2026-12-26T12:00:00Z" }; } });
  await shows("Codex", "Paused by the provider");
  const result = card("Codex").getByTestId("result");
  expect(result.textContent).toMatch(/asked for a pause. It can be read again /);
  expect(result.querySelector("time")?.dateTime).toBe("2026-12-26T12:00:00Z");
});

it("can disconnect a signed-in account even when its limits are throttled", async () => {
  const user = launch({ codex_account: () => codex.busy });
  await shows("Codex", "Paused by the provider");
  await user.click(button("Disconnect Codex"));
  await shows("Codex", "Not connected");
});

it("rechecks a changed account immediately on focus and coalesces overlapping checks", async () => {
  const user = launch({ codex_account: () => codex.weekly_only });
  await shows("Codex", "Connected");
  let answer = (_: unknown) => {};
  answers.codex_account = () => new Promise(resolve => { answer = resolve; });
  await focus();
  await focus();
  expect(ran("codex_account")).toBe(2);
  // Nothing flickers or is announced while it looks.
  expect(status("Codex")).toBe("Connected");
  await act(async () => answer(codex.api_key));
  await shows("Codex", "Connected, no subscription limits");
  expect(card("Codex").getByTestId("result").textContent).not.toMatch(/Planpro/);
  await publish(2, ["codex", snapshotOf(codex.api_key)]);
  await user.click(button("Go to Overview"));
  expect(invoke).toHaveBeenCalledWith("finish_setup");
});

it("completes the flow by keyboard and announces a retry", async () => {
  let tries = 0;
  const user = launch({ codex_account: () => {
    if (!tries++) throw null;
    return codex.short_and_weekly;
  } });
  await shows("Codex", "Check failed");
  await tabTo(user, "Check Codex");
  let answer = (_: unknown) => {};
  answers.codex_account = () => new Promise(resolve => { answer = resolve; });
  await user.keyboard("{Enter}");
  expect(status("Codex")).toBe("Checking Codex…");
  expect(document.activeElement).toBe(button("Check Codex"));
  await act(async () => answer(codex.short_and_weekly));
  await shows("Codex", "Connected");

  await tabTo(user, "Disconnect Codex");
  await user.keyboard("{Enter}");
  await shows("Codex", "Not connected");
  expect(document.activeElement).toBe(button("Connect Codex"));
  await user.keyboard("{Enter}");
  await act(async () => answer(codex.short_and_weekly));
  await shows("Codex", "Connected");

  // Tab leaves the last button for the page again, so nothing traps the focus.
  await tabTo(user, "Skip for now");
  await user.tab();
  expect(document.activeElement).toBe(document.body);
  await user.tab({ shift: true });
  await user.keyboard("{Enter}");
  expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 }));
});

it("reads nothing after a disconnect, also when a check was still running", async () => {
  const user = launch({ codex_account: () => codex.short_and_weekly });
  await shows("Codex", "Connected");
  let late = (_: unknown) => {};
  answers.codex_account = () => new Promise(resolve => { late = resolve; });
  answers.disconnect_provider = () => ({ saved: false });
  await user.click(button("Check Codex"));
  await user.click(button("Disconnect Codex"));
  await shows("Codex", "Not connected");
  expect(invoke).toHaveBeenCalledWith("disconnect_provider", { provider: "codex" });
  expect(card("Codex").getByRole("alert").textContent).toMatch(/connects again when you reopen/);
  await act(async () => late(codex.short_and_weekly));
  await focus();
  expect(status("Codex")).toBe("Not connected");
  expect(ran("codex_account")).toBe(2);
});

const installation = (id: number, resolved: string, status: unknown, in_use = false) => ({
  id: `00000000-0000-4000-8000-00000000000${id}`, provider: "codex", path: resolved, resolved,
  kind: null, status, version: typeof status === "string" && status === "ready" ? "1.0.0" : null, in_use,
});

it("asks before it uses an unfamiliar CLI, and names it", async () => {
  const user = launch({
    codex_account: none("needs_confirmation"),
    provider_installations: ({ provider }) => provider === "codex"
      ? [installation(1, "/opt/tools/codex", "needs_confirmation"), installation(2, "/usr/bin/codex", { broken: "unknown_wrapper" })] : [],
    choose_installation: () => ({ saved: false }),
  });
  await shows("Codex", "Needs your choice");
  // It opens by itself, because nothing works before the choice.
  await screen.findByText("/opt/tools/codex");
  expect(button(/Choose which Codex/).getAttribute("aria-expanded")).toBe("true");
  const use = screen.getAllByRole("button", { name: "Use this one" });
  expect(use).toHaveLength(1);
  expect(document.getElementById(use[0].getAttribute("aria-describedby")!)?.textContent).toBe("/opt/tools/codex");
  expect(document.body.textContent).toMatch(/Use it only if you installed it there/);

  answers.codex_account = () => codex.short_and_weekly;
  await user.click(use[0]);
  await shows("Codex", "Connected");
  expect(invoke).toHaveBeenCalledWith("choose_installation",
    { provider: "codex", installation: "00000000-0000-4000-8000-000000000001" });
  expect(document.activeElement).toBe(button("Check Codex"));
  expect(card("Codex").getByRole("alert").textContent).toMatch(/holds until you close/);
});

it("finds a CLI with the file picker", async () => {
  const list: unknown[] = [];
  const user = launch({ provider_installations: () => list, locate_installation: () => false });
  await shows("Codex", "Not installed");
  await user.click(button("Choose which Codex to use"));
  await screen.findByText("No Codex was found on this computer.");
  const find = button("Find Codex on this computer…");
  await user.click(find);
  expect(document.activeElement).toBe(find);

  answers.locate_installation = () => { throw "unsafe_location"; };
  await user.click(find);
  expect((await screen.findByRole("alert")).textContent).toMatch(/Other programs can change that folder/);

  answers.locate_installation = () => {
    list.push(installation(3, "/elsewhere/codex", "needs_confirmation"));
    return true;
  };
  await user.click(find);
  await screen.findByText("/elsewhere/codex");
  // The window sent no path, and what it found is next in the tab order.
  expect(invoke).toHaveBeenLastCalledWith("provider_installations", { provider: "codex" });
  expect(invoke).toHaveBeenCalledWith("locate_installation", { provider: "codex" });
  await user.tab();
  expect(document.activeElement).toBe(button("Use this one"));
});

it("skips setup once it is finished", async () => {
  launch({ setup_state: undecided(true) });
  await screen.findByRole("heading", { name: "No subscriptions connected" });
  expect(ran("codex_account")).toBe(0);
});

it("says that setup returns when it couldn’t be saved", async () => {
  const user = launch({ finish_setup: () => ({ saved: false }) });
  await user.click(await screen.findByRole("button", { name: "Skip for now" }));
  expect((await screen.findByRole("alert")).textContent).toMatch(/setup opens again next time/);
});

it("reads nothing by itself when nobody knows what was disconnected", async () => {
  location.hash = "#settings";
  launch({ setup_state: () => { throw null; } });
  await screen.findByRole("button", { name: "Connect Codex" });
  await focus();
  for (const cmd of ["codex_account", "claude_account", "open_code_account"]) expect(ran(cmd)).toBe(0);
});
