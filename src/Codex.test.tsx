// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import payloads from "../fixtures/codex-account-v1.json";
import { Codex } from "./Codex";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

afterEach(() => {
  cleanup();
  vi.mocked(invoke).mockReset();
});

async function check(answer: () => Promise<unknown>) {
  vi.mocked(invoke).mockImplementation(answer);
  const user = userEvent.setup();
  render(<Codex />);
  expect(invoke).not.toHaveBeenCalled();
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Check Codex" }));
  await user.keyboard("{Enter}");
  expect(invoke).toHaveBeenCalledExactlyOnceWith("codex_account");
  return screen.getByRole("status");
}

const untested = /0\.999\.0.*Not tested with this version/;

it.each([
  ["short_and_weekly", [/Planplus/, /5-hour limit25% used, resets/, /Weekly limit80% used, resets/], [untested]],
  ["weekly_only", [/Planpro/, /Weekly limit80% used/], [/5-hour/]],
  ["signed_out", [/signed out of Codex.*codex login/], [/% used/, /Plan/]],
  ["api_key", [/Sign-inAPI key/, /uses an API key.*no subscription limits/], [/% used/, /signed out/]],
  ["untested", [untested, /25% used/], []],
  ["untested_unreadable_limits", [untested, /Planplus/, /can’t read.*Settings > Usage/], [/% used/]],
  ["busy", [/Planplus/, /Codex is busy/], [/% used/]],
  ["unreadable", [/can’t read.*codex login status/], [/% used/]],
] as const)("shows %s", async (name, present, absent) => {
  const status = await check(async () => payloads[name]);
  await vi.waitFor(() => expect(status.textContent).toMatch(present[0]));
  for (const text of present) expect(status.textContent).toMatch(text);
  for (const text of absent) expect(status.textContent).not.toMatch(text);
  // Nothing offers to start a period.
  expect(screen.getAllByRole("button")).toHaveLength(1);
});

it("shows both reset instants", async () => {
  await check(async () => payloads.short_and_weekly);
  const times = await vi.waitFor(() => {
    const all = [...document.querySelectorAll("time")];
    expect(all).toHaveLength(2);
    return all;
  });
  expect(times.map(time => time.dateTime)).toEqual(["2026-12-26T12:00:00Z", "2026-12-30T00:00:00Z"]);
});

it.each([
  ["missing", /wasn’t found/],
  ["needs_confirmation", /doesn’t know/],
  ["unsafe_location", /other programs can change/],
  [{ broken: "unknown_wrapper" }, /can’t be run/],
  [{ broken: "node_missing" }, /needs Node.js/],
])("explains a CLI that is %s", async (no_cli, text) => {
  const { sign_in, limits } = payloads.untested;
  const status = await check(async () => ({ version: null, sign_in, limits, answer: { no_cli } }));
  await vi.waitFor(() => expect(status.textContent).toMatch(text));
  expect(status.textContent).not.toMatch(/Not tested/);
});

it("checks once at a time and recovers from a failure", async () => {
  let fail = (_: Error) => {};
  const status = await check(() => new Promise((_, reject) => { fail = reject; }));
  expect(status.textContent).toMatch(/Checking/);
  const user = userEvent.setup();
  await user.keyboard("{Enter}");
  expect(invoke).toHaveBeenCalledTimes(1);
  fail(Error("host"));
  await screen.findByText(/didn’t finish/);
  await user.keyboard("{Enter}");
  expect(invoke).toHaveBeenCalledTimes(2);
});
