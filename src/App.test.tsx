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
    new Set(["app_version", "storage_status", "setup_state", "subscriptions", "claude_status_line"]));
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
  screen.getByRole("alert");
});
