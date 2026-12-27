// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import fixture from "../fixtures/subscriptions-v1.json";
import monitorOnly from "../fixtures/monitor-only-v1.json";
import openCode from "../fixtures/opencode-account-v1.json";
import waitFixture from "../fixtures/suggestions-v1.json";
import { subscriptionsV1, snapshotV1, suggestionsV1, type SubscriptionsV1 } from "./contracts";
import { readSubscriptions, readSuggestions, refreshSubscription, onSubscriptions } from "./desktop";
import { Overview } from "./Overview";
import { countdown, localTime } from "./Usage";
import { known, metersOf } from "./checked";

vi.mock("./desktop", () => ({
  readSubscriptions: vi.fn(), readSuggestions: vi.fn(), refreshSubscription: vi.fn(), onSubscriptions: vi.fn(),
}));

let state: SubscriptionsV1;
let publish: (s: SubscriptionsV1) => void;
beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-01-01T04:59:58Z"));
  state = subscriptionsV1.parse(fixture);
  state.subscriptions = state.subscriptions.slice(0, 1);
  state.subscriptions[0].problem = null;
  for (const meter of metersOf(state.subscriptions[0].snapshot!)) {
    meter.freshness = "fresh";
    meter.observed_at = { known: "2026-01-01T04:59:00Z" };
  }
  vi.mocked(readSubscriptions).mockResolvedValue(state);
  vi.mocked(readSuggestions).mockResolvedValue({ waiting: [], available: [] });
  vi.mocked(refreshSubscription).mockResolvedValue(state);
  vi.mocked(onSubscriptions).mockImplementation(async show => {
    publish = show;
    return () => {};
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
  localStorage.clear();
});

async function open(resets = new Map<string, string>()) {
  await act(async () => { render(<Overview resets={resets} empty={null} />); });
}

it("labels each pool and explains the weekly block even with the whole short allowance left", async () => {
  const meters = metersOf(state.subscriptions[0].snapshot!);
  [0, 100, 99].forEach((used, i) => {
    meters[i].reading = { known: { usage: { percentage: { used, native: { missing: "unsupported" } } }, window: "unknown" } };
  });
  await open();
  screen.getByText("Billing pool 2");
  screen.getByText(/Weekly limit exhausted for this account.*isn’t included.*paid credits/);
  const bars = screen.getAllByRole("meter");
  expect(bars.map(bar => bar.getAttribute("aria-valuetext"))).toEqual(["0% used", "100% used", "99% used"]);
  screen.getByRole("meter", { name: /Model group · alpha/ });
  screen.getByRole("meter", { name: /Shared/ });
  for (const remaining of [100, 0, 1]) screen.getByText(remaining + "% remaining");
  for (const mood of ["Full udder", "Milked dry", "Last drops"]) screen.getByText(mood);
});

it("asks once at expiry, retains the old value through an unchanged reply and accepts new evidence", async () => {
  const resets = new Map<string, string>();
  await open(resets);
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(refreshSubscription).not.toHaveBeenCalled();
  await act(() => vi.advanceTimersByTimeAsync(1000));
  screen.getByText(/Reset pending/);
  screen.getByText(/Last seen · 25% used/);
  // An old reading says nothing about how it stands now.
  expect(screen.queryByText("Flowing")).toBeNull();
  await act(() => vi.advanceTimersByTimeAsync(10000));
  cleanup();
  await open(resets);
  screen.getByText(/Reset pending/);
  expect(refreshSubscription).toHaveBeenCalledExactlyOnceWith("codex");
  const next = structuredClone(state);
  next.revision++;
  const meter = metersOf(next.subscriptions[0].snapshot!)[0];
  meter.observed_at = { known: "2026-01-01T05:00:12Z" };
  meter.reset_at = { known: "2026-01-01T10:00:12Z" };
  act(() => publish(next));
  expect(screen.queryByText(/Reset pending/)).toBeNull();
  screen.getByText("75% remaining");
});

it.each([
  ["America/New_York", "2026-03-08T06:59:00Z", "2026-03-08T07:01:00Z", "1:59", "3:01"],
  ["America/New_York", "2026-11-01T05:59:00Z", "2026-11-01T06:01:00Z", "1:59", "1:01"],
  ["Asia/Tokyo", "2026-01-01T14:59:00Z", "2026-01-01T15:01:00Z", "Jan 1", "Jan 2"],
])("counts elapsed time in %s from %s", (zone, from, to, before, after) => {
  expect(localTime(from, zone, "en-US")).toContain(before);
  expect(localTime(to, zone, "en-US")).toContain(after);
  expect(countdown(Date.parse(to) - Date.parse(from))).toBe("2m 0s");
});

it("distinguishes missing limits, a passive reset and a failed check", async () => {
  const [, claude, go] = subscriptionsV1.parse(fixture).subscriptions;
  go.snapshot = snapshotV1.parse(openCode.go.answer.read.snapshot);
  state.subscriptions.push(claude, go);
  const pools = known(state.subscriptions[0].snapshot!.pools)!;
  pools[0].meters = { missing: "unsupported" };
  metersOf(state.subscriptions[0].snapshot!)[0].reading = { missing: "unsupported" };
  vi.mocked(refreshSubscription).mockRejectedValueOnce(Error());
  await open();
  const codex = within(screen.getByRole("region", { name: "Codex" }));
  codex.getByText("Usage not reported");
  expect(codex.queryByRole("meter")).toBeNull();
  await act(async () => fireEvent.click(codex.getByText("Refresh")));
  codex.getByText("Retry");
  await act(() => vi.advanceTimersByTimeAsync(3000));
  screen.getByText(/supply a new status line/);
  expect(refreshSubscription).toHaveBeenLastCalledWith("claude_code");
  const goRow = within(screen.getByRole("region", { name: "OpenCode" }));
  goRow.getByText("Limits not reported.");
  goRow.getByText(/can’t confirm a Go subscription/);
  expect(goRow.queryByRole("meter")).toBeNull();
});

it("keeps focus on refresh and restores visibility independently of the connection", async () => {
  await open();
  const button = screen.getByText("Refresh");
  button.focus();
  await act(async () => fireEvent.click(button));
  expect(document.activeElement).toBe(button);
  fireEvent.click(screen.getByText("Hide"));
  cleanup();
  await open();
  expect(screen.queryByRole("meter")).toBeNull();
  fireEvent.click(screen.getByText("Show"));
  expect(screen.getAllByRole("meter")).toHaveLength(3);
  expect(refreshSubscription).toHaveBeenCalledTimes(1);
});

it("ages passive readings without another event or a provider check", async () => {
  const claude = subscriptionsV1.parse(fixture).subscriptions[1];
  state.subscriptions = [claude];
  vi.setSystemTime(new Date("2026-01-01T00:59:59Z"));
  await open();
  expect(screen.queryByText(/Stale/)).toBeNull();
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.getAllByText(/Stale/)).toHaveLength(2);
  expect(refreshSubscription).not.toHaveBeenCalled();
});

it("scopes exhaustion to the model group and warns about paid credits", async () => {
  const meter = metersOf(state.subscriptions[0].snapshot!)[0];
  meter.reading = { known: { usage: { percentage: { used: 100, native: { missing: "unsupported" } } }, window: "exhausted" } };
  await open();
  screen.getByText(/5-hour limit exhausted for model group alpha.*isn’t included.*paid credits/);
});

it("omits seconds for a day or more and keeps them below a day", () => {
  const day = 86_400_000;
  const long = 2 * day + 18 * 3_600_000 + 40 * 60_000;
  expect(countdown(long + 59000)).toBe("2d 18h 40m");
  expect(countdown(long)).toBe("2d 18h 40m");
  expect(countdown(day)).toBe("1d 0h 0m");
  expect(countdown(day - 1000)).toBe("23h 59m 59s");
});

it("defers countdown refresh while hidden and catches up on return", async () => {
  await open();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  try {
    fireEvent(document, new Event("visibilitychange"));
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(refreshSubscription).not.toHaveBeenCalled();
    hidden.mockReturnValue(false);
    await act(async () => { fireEvent(document, new Event("visibilitychange")); });
    expect(refreshSubscription).toHaveBeenCalledExactlyOnceWith("codex");
  } finally {
    hidden.mockRestore();
  }
});

const suggestions = () => screen.queryByRole("region", { name: "Suggestions" });

it("suggests a provider with the reason, keeps it through a refresh and withdraws it when it expires", async () => {
  vi.setSystemTime(new Date("2026-01-01T05:50:00Z"));
  const wait = suggestionsV1.parse(waitFixture);
  vi.mocked(readSuggestions).mockResolvedValueOnce(wait);
  await open();
  const shown = within(suggestions()!);
  shown.getByText("Limit used up: Codex. Confirmed capacity: Claude Code.");
  shown.getByText(/includes this use. More than the reserve of 10% is left of every reported limit/);
  shown.getByText(/Earliest confirmed reset that ends a wait: Codex/);
  expect(shown.getByRole("link", { name: /Claude Code setup/ }).getAttribute("href")).toBe("#settings");

  // The next answer takes a while. What is still valid stays.
  let answer = (_: typeof wait) => {};
  vi.mocked(readSuggestions).mockReturnValueOnce(new Promise(resolve => { answer = resolve; }));
  await act(async () => publish({ ...structuredClone(state), revision: state.revision + 1 }));
  expect(readSuggestions).toHaveBeenCalledTimes(2);
  shown.getByText(/Confirmed capacity: Claude Code/);
  const available = wait.available.map(one => ({ ...one, until: "2026-01-01T05:55:00Z" }));
  await act(async () => answer({ ...wait, available }));
  shown.getByText(/Confirmed capacity: Claude Code/);

  await act(() => vi.advanceTimersByTimeAsync(5 * 60_000));
  shown.getByText(/No other connected subscription has confirmed capacity/);
  shown.getByText(/Earliest confirmed reset that ends a wait: Codex/);
  await act(() => vi.advanceTimersByTimeAsync(5 * 60_000));
  expect(suggestions()).toBeNull();
});

it("shows the earliest reset and remembers that suggestions are hidden", async () => {
  vi.setSystemTime(new Date("2026-01-01T05:50:00Z"));
  const [codex] = suggestionsV1.parse(waitFixture).waiting;
  vi.mocked(readSuggestions).mockResolvedValue({ available: [], waiting: [
    { ...codex, reset: "2026-01-08T00:00:00Z" }, { ...codex, provider: "claude_code" }, { ...codex, provider: "open_code", reset: null },
  ] });
  await open();
  screen.getByText(/Earliest confirmed reset that ends a wait: Claude Code/);
  fireEvent.click(screen.getByRole("button", { name: "Hide suggestions" }));
  cleanup();
  await open();
  expect(within(suggestions()!).queryByRole("status")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Show suggestions" }));
  within(suggestions()!).getByRole("status");
});

it("shows every limit of a provider without a five-hour period", async () => {
  vi.setSystemTime(new Date("2026-01-01T00:01:00Z"));
  state = subscriptionsV1.parse(monitorOnly);
  vi.mocked(readSubscriptions).mockResolvedValue(state);
  await open();
  const bars = screen.getAllByRole("meter");
  expect(bars.map(bar => [bar.getAttribute("aria-label"), bar.getAttribute("aria-valuetext")]))
    .toEqual([["Weekly limit · Account", "35% used"], ["Monthly limit · Account", "28% used"]]);
  screen.getByText("Example");
  expect(screen.getAllByText(/^in \d+d/)).toHaveLength(2);
  expect(screen.queryByText(/5-hour|not reported$/)).toBeNull();
});
