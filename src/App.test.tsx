// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, TauriEvent: {} }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ listen: async () => () => {} }) }));

function host(version: () => Promise<unknown>, storage: () => Promise<unknown> = async () => null) {
  vi.mocked(invoke).mockImplementation(async cmd => {
    if (cmd === "storage_status") return storage();
    if (cmd === "app_version") return version();
    if (cmd === "subscriptions") return { version: "v1", revision: 0, subscriptions: [] };
    if (cmd === "schedules") return { readable: true, unsaved: false, zone: "UTC", grace_minutes: 10, subscriptions: [], unplanned: [] };
    if (cmd === "queue") return { on: false, limits: { reset_minutes: "45", short_left: "40", idle_minutes: "20", long_left: "30", result_days: "7" },
      margin_minutes: 5, most_minutes: 30, most_bytes: 65536, accounts: [], tasks: [], first: null, checked_at: "2026-01-01T00:00:00Z" };
    if (cmd === "activity") return { rows: [], more: false };
    if (cmd === "notices") return [];
    if (cmd === "reminder_choices") return { quiet: null, details: false, retention_days: 30, access: "unknown" };
    // Every provider was disconnected here, so nothing is read.
    if (cmd === "setup_state") return { finished: true, connections: ["codex", "claude_code", "open_code"]
      .map(provider => ({ provider, connected: false })) };
    throw Error(cmd);
  });
}

afterEach(() => {
  cleanup();
  history.replaceState(null, "", "/");
});

it("opens offline and reaches each empty page by keyboard", async () => {
  host(async () => "1.2.3");
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("v1.2.3");
  expect(invoke).toHaveBeenCalledWith("app_version");
  expect(screen.queryByRole("alert")).toBeNull();
  for (const name of ["Overview", "Schedule", "Activity", "Settings"]) {
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("link", { name }));
    await user.keyboard("{Enter}");
    await screen.findByRole("heading", { name, level: 1 });
    expect((await screen.findAllByRole("heading", { level: 2 }))[0].textContent).toMatch(name === "Settings" ? "Providers" : /^No /);
  }
  // A disconnected CLI runs only when asked.
  await screen.findByRole("button", { name: "Connect Codex" });
  screen.getByRole("button", { name: "Connect Claude Code" });
  screen.getByRole("button", { name: "Connect OpenCode" });
  expect(new Set(vi.mocked(invoke).mock.calls.map(([cmd]) => cmd))).toEqual(
    new Set(["desktop_status", "app_version", "storage_status", "setup_state", "subscriptions", "schedules", "claude_status_line",
      "activity", "notices", "reminder_choices", "queue"]));
});

it.each(["missing", "failed"])("keeps navigation available for a %s version", async kind => {
  host(async () => {
    if (kind === "missing") return "";
    throw new Error("offline");
  });
  location.hash = "#unknown";
  render(<App />);
  await screen.findByText(/Version unavailable/);
  screen.getByRole("link", { name: "Overview", current: "page" });
});

it.each([
  ["newer_version", /newer version.*Update MilkMySub/],
  ["locked", /Another program.*Close other copies/],
  ["disk_full", /free disk space.*Free some space/],
  ["damaged", /can’t be read.*Restore it from a backup/],
  ["inaccessible", /can’t open its data folder.*Check that/],
  ["unexpected", /couldn’t check.*Reopen MilkMySub/],
])("explains %s storage on every page", async (reason, text) => {
  host(async () => "1.2.3", async () => reason);
  const user = userEvent.setup();
  render(<App />);
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toMatch(/^Automatic requests are blocked/);
  expect(alert.textContent).toMatch(text);
  await user.click(screen.getByRole("link", { name: "Schedule" }));
  await screen.findByRole("heading", { name: "Schedule", level: 1 });
  screen.getByText("Automatic requests are blocked");
  screen.getByText(text);
});

it("pauses on the schedule page with the same state as the tray", async () => {
  location.hash = "#schedule";
  host(async () => "1.2.3");
  const fallback = vi.mocked(invoke).getMockImplementation()!;
  const status = { saved: true, can_hide: false, close_to_tray: false, login: false, failed: false };
  vi.mocked(invoke).mockImplementation(async (cmd, args) =>
    cmd === "desktop_status" ? { ...status, paused: false, revision: 0 }
      : cmd === "desktop_action" ? { ...status, paused: true, saved: false, revision: 1 }
      // Pausing has to work without the saved schedules.
      : cmd === "schedules" ? Promise.reject("not_saved") : fallback(cmd, args));
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Pause" }));
  expect(invoke).toHaveBeenCalledWith("desktop_action", { action: "pause" });
  await screen.findByRole("button", { name: "Resume" });
  screen.getByText(/paused for this session only/);
  screen.getByText("The schedules couldn’t be shown");
  expect(screen.queryByRole("button", { name: "Quit MilkMySub" })).toBeNull();
});

it("waits for pause confirmation, exposes failed saves and quits from Settings", async () => {
  const user = userEvent.setup();
  location.hash = "#settings";
  const status = { paused: false, saved: true, can_hide: false, close_to_tray: false,
    login: false, failed: false, revision: 0 };
  let finish!: () => void;
  const pending = new Promise<void>(resolve => { finish = resolve; });
  host(async () => "1.2.3");
  const fallback = vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation(async (cmd, args) => {
    if (cmd === "desktop_status") return status;
    if (cmd === "desktop_action") {
      expect(args).toEqual({ action: "pause" });
      await pending;
      return { ...status, paused: true, saved: false, revision: 1 };
    }
    if (cmd === "quit") return;
    return fallback(cmd, args);
  });
  render(<App />);
  const pause = await screen.findByRole("button", { name: "Pause" });
  screen.getByText(/Close to tray is unavailable/);
  expect(screen.queryByRole("checkbox", { name: "Close to tray" })).toBeNull();
  pause.focus();
  await user.keyboard("{Enter}");
  expect(document.activeElement).toBe(pause);
  expect(pause.textContent).toBe("Pause");
  expect(pause.getAttribute("aria-disabled")).toBe("true");
  finish();
  await screen.findByText(/paused for this session only/);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Resume" }));
  await user.tab();
  expect(document.activeElement).toBe(screen.getByText("Save pause again"));
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole("checkbox", { name: "Start at login" }));
  await user.tab();
  expect(document.activeElement).toBe(screen.getByText("Quit MilkMySub"));
  await user.keyboard("{Enter}");
  expect(invoke).toHaveBeenCalledWith("quit");
});
