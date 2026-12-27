// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import fixtures from "../fixtures/schedules-v1.json";
import { schedulesV1, type ScheduleFormV1, type SchedulesV1 } from "./contracts";
import { Schedules } from "./Schedule";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}), TauriEvent: {} }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ listen: async () => () => {} }) }));

type Name = keyof typeof fixtures;
/** The first subscription of a view that the host itself has written. */
function view(name: Name, edit: (view: SchedulesV1) => void = () => {}): SchedulesV1 {
  const parsed = schedulesV1.parse(structuredClone(fixtures[name]));
  parsed.subscriptions.length = 1;
  edit(parsed);
  return parsed;
}
let shown: SchedulesV1;
let answers: Record<string, (args: any) => unknown>;
const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === command).map(([, args]) => args as any);

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(listen).mockClear();
  answers = {
    schedules: () => shown,
    time_zones: () => ["Europe/Berlin", "UTC"],
    preview_schedule: () => fixtures.ready.subscriptions[0].saved!.preview,
  };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (!answers[command]) throw Error(command);
    return answers[command](args);
  });
});
afterEach(cleanup);

async function open(first: SchedulesV1) {
  shown = first;
  render(<Schedules empty={<h2>No schedule set</h2>} />);
  await waitFor(() => expect(screen.queryByText("Reading schedules…")).toBeNull());
  return userEvent.setup();
}
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const refuse = (reason: unknown) => () => Promise.reject(reason);

it.each(Object.keys(fixtures) as Name[])("reads the host’s view: %s", name => {
  expect(schedulesV1.parse(fixtures[name])).toEqual(fixtures[name]);
});

it("shows the 07:00 request, one hour saved and both timelines, labelled as estimates", async () => {
  await open(view("ready"));
  const day = screen.getAllByRole("listitem").find(item => /Request 07:00/.test(item.textContent!))!;
  expect(day.textContent).toMatch(/Estimated savings: 1 h of waiting/);
  within(day).getByRole("heading", { name: "Without a request: about 3 h of waiting" });
  within(day).getByRole("heading", { name: "With the request: about 2 h of waiting" });
  expect(day.textContent).toMatch(/calculated, not reported/);
  screen.getByText(/Waiting times are estimates/);
  screen.getByText(/based on limits read/);
  expect(document.querySelectorAll(".days > li")).toHaveLength(7);
  expect(new Set(vi.mocked(invoke).mock.calls.map(([name]) => name))).toEqual(new Set(["schedules"]));
});

it("can’t be enabled while automatic sending is locked, and says why", async () => {
  const user = await open(view("locked"));
  const enable = button("Enable automatic sending");
  expect(enable.getAttribute("aria-disabled")).toBe("true");
  const why = document.getElementById(enable.getAttribute("aria-describedby")!)!;
  expect(why.textContent).toMatch(/isn't available yet/);
  expect(why.textContent).toMatch(/reminder/);
  await user.click(enable);
  expect(screen.queryByRole("group", { name: "Confirm automatic sending" })).toBeNull();
  expect(calls("enable_schedule")).toEqual([]);
  // Temporary and permanent reasons are apart.
  screen.getByRole("heading", { name: "Not possible with this app or subscription now" });
  expect(screen.queryByRole("heading", { name: /^Temporary/ })).toBeNull();
});

it("tells a temporary reason from a limitation", async () => {
  const check = (name: string) => screen.getByRole("heading", { name }).parentElement!.textContent;
  await open(view("ready", ({ subscriptions: [{ saved }] }) => {
    saved!.preview!.check!.temporary = [{ reason: "Offline.", instead: "Wait." }];
    saved!.preview!.check!.limitation = [{ reason: "Not tested.", instead: "Update." }];
    saved!.preview!.check!.changeable = [{ reason: "Paused.", instead: "Resume." }];
  }));
  expect(check("Temporary, the app checks again by itself")).toMatch(/Offline\. Wait\./);
  expect(check("Not possible with this app or subscription now")).toMatch(/Not tested\. Update\./);
  expect(check("You can change this")).toMatch(/Paused\. Resume\./);
});

it("offers only the reminder without a five-hour limit", async () => {
  await open(view("weekly"));
  expect(button("Enable automatic sending").getAttribute("aria-disabled")).toBe("true");
  expect(screen.getAllByText(/no short usage period/).length).toBeGreaterThan(0);
  screen.getByText(/You can choose a reminder/);
  expect(screen.queryByText(/Estimated savings/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Skip next request" })).toBeNull();
});

it("confirms every value before it enables, and only that revision", async () => {
  const user = await open(view("ready"));
  await user.click(button("Enable automatic sending"));
  const panel = screen.getByRole("group", { name: "Confirm automatic sending" });
  expect(panel.contains(document.activeElement)).toBe(true);
  for (const text of [/synthetic hello/, /Codex/, /09:00–18:00/, /UTC/, /07:00/, /cost money/, /10 minutes late/, /until you confirm again/])
    expect(panel.textContent).toMatch(text);
  expect(calls("enable_schedule")).toEqual([]);
  answers.enable_schedule = () => view("on");
  await user.click(within(panel).getByRole("button", { name: "Enable automatic sending" }));
  await screen.findByText("Automatic sending is on");
  const { pool, saved } = view("ready").subscriptions[0];
  expect(calls("enable_schedule")).toEqual([{ pool, revision: saved!.revision, first: saved!.next!.request.at }]);

  answers.disable_schedule = () => view("changed");
  await user.click(button("Switch off automatic sending"));
  await screen.findByText(/off until you confirm the changed schedule/);
  expect(calls("disable_schedule")).toEqual([{ pool }]);
});

it.each([
  ["moved", /next request has changed/],
  [{ not_possible: [{ reason: "Signed out.", instead: "Sign in." }] }, /Signed out\. Sign in\./],
  ["not_saved", /couldn’t be saved/],
])("explains a refused confirmation", async (reason, text) => {
  const user = await open(view("ready"));
  answers.enable_schedule = refuse(reason);
  await user.click(button("Enable automatic sending"));
  await user.click(button("Enable automatic sending"));
  expect((await screen.findByRole("alert")).textContent).toMatch(text);
  screen.getByText("Schedule saved, automatic sending is off");
});

it("skips the next request and takes that back", async () => {
  const user = await open(view("on"));
  answers.skip_request = ({ workDate }) => view(workDate ? "skipped" : "on");
  await user.click(button("Skip next request"));
  await screen.findByText(/The request for .* is skipped/);
  expect(screen.getByText("Next request").nextSibling!.textContent).toMatch(/2.*07:00/);
  await user.click(button("Undo skip"));
  await screen.findByRole("button", { name: "Skip next request" });
  expect(calls("skip_request").map(({ revision, workDate }) => [revision, workDate])).toEqual([
    [view("on").subscriptions[0].saved!.revision, "2026-01-01"],
    [view("skipped").subscriptions[0].saved!.revision, null],
  ]);
});

it("drops the edits on cancel and saves nothing", async () => {
  const user = await open(view("ready"));
  await user.click(button("Edit schedule"));
  const start = screen.getByLabelText("Work starts") as HTMLInputElement;
  const message = screen.getByLabelText("Text to send") as HTMLInputElement;
  await user.clear(message);
  await user.type(message, "changed");
  await user.click(screen.getByLabelText("Saturday"));
  await user.click(button("Cancel"));
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Codex" }));
  expect(screen.queryByText(/changed/)).toBeNull();
  await user.click(button("Edit schedule"));
  expect((screen.getByLabelText("Text to send") as HTMLInputElement).value).toBe("synthetic hello");
  expect((screen.getByLabelText("Saturday") as HTMLInputElement).checked).toBe(false);
  expect(start.value).toBe("09:00");
  const used = new Set(vi.mocked(invoke).mock.calls.map(([name]) => name));
  for (const name of used) expect(["schedules", "time_zones", "preview_schedule"]).toContain(name);
});

it("sets up a schedule by keyboard and ties each error to its input", async () => {
  const user = await open(view("new"));
  screen.getByText("No schedule");
  button("Set up a schedule").focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Monday")));
  await user.click(button("Add a break"));
  await user.click(screen.getByLabelText("Choose the time"));
  answers.save_schedule = refuse({ problems: [
    { field: "breaks.0", text: "Enter both times of the break." },
    { field: "request", text: "Enter a time, such as 07:00." },
    { field: "active_minutes", text: "Enter whole minutes." },
  ] });
  await user.click(button("Save schedule"));
  await screen.findByText("Nothing was saved. Correct the marked fields.");
  const described = (label: string | RegExp) => screen.getByLabelText(label).getAttribute("aria-describedby")!
    .split(" ").map(id => document.getElementById(id)!.textContent).join(" ");
  expect(document.activeElement).toBe(screen.getByLabelText("Break 1 starts"));
  expect(described("Break 1 ends")).toMatch(/both times/);
  expect(described("Request at")).toMatch(/such as 07:00.*wouldn’t reduce your waiting, the app skips it/);
  expect(described(/^Minutes of work/)).toMatch(/whole minutes.*own estimate/);
  expect(screen.getByLabelText("Work starts").getAttribute("aria-invalid")).toBeNull();

  await user.click(button("Remove break 1"));
  expect(document.activeElement).toBe(button("Add a break"));
  await user.click(screen.getByLabelText("Find the time for me"));
  await user.type(screen.getByLabelText(/^Minutes of work/), "180");
  await user.click(screen.getByLabelText(/^Remind me/));
  answers.save_schedule = () => view("locked");
  await user.click(button("Save schedule"));
  await screen.findByText("Schedule saved, automatic sending is off");
  const saved = calls("save_schedule").at(-1);
  expect(saved.revision).toBe(0);
  const expected: ScheduleFormV1 = { ...view("new").subscriptions[0].form, active_minutes: "180", reminder: true };
  expect(saved.form).toEqual(expected);
});

it("doesn’t overwrite a newer schedule, and can load it", async () => {
  const user = await open(view("ready"));
  await user.click(button("Edit schedule"));
  answers.save_schedule = refuse("outdated");
  shown = view("changed");
  await user.click(button("Save schedule"));
  await screen.findByText(/was changed after you opened it/);
  await user.click(button("Load the current schedule"));
  await waitFor(() => expect((screen.getByLabelText("Text to send") as HTMLInputElement).value).toBe("another hello"));
  answers.save_schedule = () => view("changed");
  await user.click(button("Save schedule"));
  await screen.findByRole("button", { name: "Edit schedule" });
  expect(calls("save_schedule").map(({ revision }) => revision)).toEqual(
    [view("ready"), view("changed")].map(({ subscriptions: [{ saved }] }) => saved!.revision));
});

it("keeps an open edit when it is switched off meanwhile", async () => {
  const user = await open(view("on"));
  await user.click(button("Edit schedule"));
  screen.getByText(/switches automatic sending off until you confirm/);
  await user.type(screen.getByLabelText("Text to send"), "!");
  answers.disable_schedule = () => view("changed");
  await user.click(button("Switch off automatic sending"));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Switch off automatic sending" })).toBeNull());
  expect((screen.getByLabelText("Text to send") as HTMLInputElement).value).toBe("synthetic hello!");
  answers.save_schedule = () => view("changed");
  await user.click(button("Save schedule"));
  await screen.findByRole("button", { name: "Edit schedule" });
  expect(calls("save_schedule")[0].revision).toBe(view("changed").subscriptions[0].saved!.revision);
});

it("previews an edit without saving it", async () => {
  const user = await open(view("new"));
  await user.click(button("Set up a schedule"));
  await screen.findByText(/This preview shows your changes/);
  answers.preview_schedule = refuse({ problems: [{ field: "end", text: "Enter a time." }] });
  await user.clear(screen.getByLabelText("Work ends"));
  await screen.findByText(/preview appears once/);
  expect(screen.queryByText("Enter a time.")).toBeNull();
  expect(calls("preview_schedule").at(-1).form.end).toBe("");
  expect(calls("save_schedule")).toEqual([]);
});

it("compares local sessions only on request and copies the median only after a second choice", async () => {
  const user = await open(view("ready"));
  const preview = shown.subscriptions[0].saved!.preview!;
  const request = preview.days[0].request!;
  answers.preview_schedule = ({ learn }) => learn ? {
    ...preview, learning: {
      sessions: 6, excluded: 2, dates: ["2025-12-15", "2025-12-22"], spread: [120, 210],
      recommendation: { request, minutes: 150, saved: 30, range: [-15, 45] },
    },
  } : preview;
  await user.click(button("Edit schedule"));
  await screen.findByText(/This preview shows your changes/);
  expect(calls("preview_schedule")[0].learn).toBe(false);
  await user.type(screen.getByLabelText(/^Minutes of work/), "{Backspace}0");
  // Typing does not hide the last preview.
  expect(screen.getByText(/This preview shows your changes/)).toBeTruthy();
  const minutes = screen.getByLabelText(/^Minutes of work/) as HTMLInputElement;
  const learn = screen.getByRole("checkbox", { name: /Compare with local history/ });
  learn.focus();
  await user.keyboard(" ");
  const evidence = await screen.findByText(/6 comparable sessions/);
  expect(evidence.textContent).toMatch(/120–210 min.*Excluded: 2/);
  expect(screen.getByText(/The median was/).textContent).toMatch(/30 min.*15 min more to 45 min less/);
  expect(minutes.value).toBe("180");
  await user.keyboard(" ");
  expect(screen.queryByText(/6 comparable sessions/)).toBeNull();
  expect(minutes.value).toBe("180");
  await user.keyboard(" ");
  await screen.findByRole("button", { name: "Use 150 minutes" });
  await user.tab();
  await user.keyboard("{Enter}");
  expect(document.activeElement).toBe(minutes);
  expect(minutes.value).toBe("150");
  expect(calls("save_schedule")).toEqual([]);
  expect(calls("enable_schedule")).toEqual([]);
});

it("shows one schedule for a shared allowance and tells two allowances apart", async () => {
  const both = schedulesV1.parse(structuredClone(fixtures.ready));
  both.subscriptions[0].uses.push({ ...both.subscriptions[0].uses[0], provider: "open_code", seen: false });
  both.subscriptions.push({ ...both.subscriptions[1], pool: { ...both.subscriptions[1].pool, allowance: crypto.randomUUID() } });
  both.subscriptions[2].model_groups = ["alpha"];
  both.subscriptions.push({ ...both.subscriptions[1], pool: { ...both.subscriptions[1].pool, allowance: crypto.randomUUID() } });
  const user = await open(both);
  expect(screen.getAllByRole("region").map(card => within(card).getByRole("heading", { level: 2 }).textContent))
    .toEqual(["Codex and OpenCode", "Codex", "Codex (alpha)", "Codex (2)"]);
  screen.getByText(/share one allowance, so they have one schedule/);
  await user.click(button("Edit schedule"));
  const cli = screen.getByLabelText("CLI that sends the request");
  expect(within(cli).getAllByRole("option").map(option => option.textContent)).toEqual(["Codex", "OpenCode"]);
});

it("says when the subscription isn’t seen and when this computer’s zone differs", async () => {
  await open(view("ready", all => {
    all.zone = "Europe/Berlin";
    all.subscriptions[0].uses[0].seen = false;
  }));
  screen.getByText("Codex doesn’t show this subscription right now. Its schedule is kept.");
  screen.getByText(/This computer is set to Europe\/Berlin/);
});

it("can switch everything off when the schedules can’t be read", async () => {
  const lost = view("new", all => { all.readable = false; all.subscriptions = []; });
  const user = await open(lost);
  screen.getByText("The saved schedules can’t be read");
  expect(screen.queryByText("No schedule set")).toBeNull();
  answers.disable_schedule = () => ({ ...lost, unsaved: true });
  await user.click(button("Switch off all schedules"));
  await screen.findByText(/off now, but this isn’t saved yet/);
  expect(screen.queryByText("All schedules are switched off.")).toBeNull();
  expect(calls("disable_schedule")).toEqual([{ pool: null }]);
});

it("explains a CLI without a schedule, and looks again after changes", async () => {
  await open(view("new", all => {
    all.subscriptions = [];
    all.unplanned = [{ provider: "open_code", why: { reason: "No account ID.", instead: "Use an alarm." } }];
  }));
  screen.getByText("No schedule set");
  screen.getByText(/No account ID\. Use an alarm\./);
  shown = view("on");
  const events = vi.mocked(listen).mock.calls;
  expect(events.map(([name]) => name)).toEqual(["subscriptions", "desktop-status", "scheduler", "reminders"]);
  act(() => (events[0][1] as () => void)());
  await screen.findByText("Automatic sending is on");
});
