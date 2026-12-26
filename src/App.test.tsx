// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ listen: async () => () => {} }),
}));

afterEach(() => {
  cleanup();
  history.replaceState(null, "", "/");
});

it("opens offline and reaches each empty page by keyboard", async () => {
  vi.mocked(invoke).mockResolvedValue("1.2.3");
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("v1.2.3");
  expect(invoke).toHaveBeenCalledWith("app_version");
  for (const name of ["Overview", "Schedule", "Activity", "Settings"]) {
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("link", { name }));
    await user.keyboard("{Enter}");
    await screen.findByRole("heading", { name, level: 1 });
    expect(screen.getByRole("heading", { level: 2 }).textContent).toMatch(/^No /);
  }
});

it.each(["missing", "failed"])("keeps navigation available for a %s version", async kind => {
  if (kind === "missing") vi.mocked(invoke).mockResolvedValue("");
  else vi.mocked(invoke).mockRejectedValue(new Error("offline"));
  location.hash = "#unknown";
  render(<App />);
  await screen.findByText(/Version unavailable/);
  screen.getByRole("link", { name: "Overview", current: "page" });
});
