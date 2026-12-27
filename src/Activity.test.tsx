// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import recorded from "../fixtures/activity-v1.json";
import reminders from "../fixtures/reminders-v1.json";
import fixtures from "../fixtures/schedules-v1.json";
import { Activity } from "./Activity";
import { activityV1, noticesV1, reminderChoicesV1, schedulesV1, type ActivityV1, type OutcomeV1 } from "./contracts";
import { Notices } from "./Notices";
import { History, Reminders, Report } from "./Reminders";
import { Schedules } from "./Schedule";

const activity = recorded.starts;

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(), TauriEvent: {} }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ listen: async () => () => {} }) }));

let answers: Record<string, (args: any) => unknown>;
let events: Record<string, () => void>;
const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === command).map(([, args]) => args as any);
const commands = () => new Set(vi.mocked(invoke).mock.calls.map(([name]) => name));
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const refuse = () => Promise.reject(null);
const rows = () => activityV1.parse(structuredClone(activity)).rows;
const row = (outcome: OutcomeV1): ActivityV1["rows"][number] => ({ ...rows()[0], outcome });

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  events = {};
  vi.mocked(listen).mockImplementation(async (name, look) => {
    events[name] = look as () => void;
    return () => {};
  });
  answers = {
    schedules: () => ({ ...fixtures.ready, subscriptions: [] }),
    activity: () => activity,
    notices: () => reminders.notices,
    reminder_choices: () => reminders.choices,
  };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (!answers[command]) throw Error(command);
    return answers[command](args);
  });
});
afterEach(cleanup);

const openActivity = async () => {
  render(<Activity empty={<h2>No activity</h2>} />);
  await waitFor(() => expect(screen.queryByText("Reading activity…")).toBeNull());
};

it("reads what the host writes", () => {
  expect(activityV1.parse(activity)).toEqual(activity);
  expect(noticesV1.parse(reminders.notices)).toEqual(reminders.notices);
  expect(reminderChoicesV1.parse(reminders.choices)).toEqual(reminders.choices);
});

it("lists requests in local time and keeps an uncertain one apart", async () => {
  await openActivity();
  const items = within(screen.getByRole("region", { name: "Requests" })).getAllByRole("listitem");
  expect(items).toHaveLength(3);
  expect(items[0].textContent).toMatch(/Skipped/);
  expect(items[0].textContent).not.toMatch(/Sent|Next reset/);
  expect(items[1].textContent).toMatch(/Uncertain, may have been sent/);
  expect(items[2].textContent).toMatch(/Accepted, reset observed/);
  expect(items[2].textContent).toMatch(/Next reset.*12:00.*as reported by the provider/);
  for (const item of items) {
    expect(item.textContent).toMatch(/07:00/);
    expect(item.textContent).toMatch(/Asia\/Tokyo/);
    expect(within(item).queryByRole("button")).toBeNull();
  }
  expect(commands()).toEqual(new Set(["schedules", "activity"]));
});

it("names a queued task and says that a stop gives nothing back", async () => {
  answers.activity = () => ({ rows: recorded.tasks, more: false });
  await openActivity();
  const text = screen.getByRole("listitem").textContent;
  expect(text).toMatch(/Queued task: Summarize a test report/);
  expect(text).toMatch(/computer was used.*A stop does not give that back/);
});

it("never shows an unknown time or reset as a value", async () => {
  answers.activity = () => ({ rows: [{ ...row("accepted"), sent: null, reset: null }, row("open"), row("failed"), row("blocked")], more: false });
  await openActivity();
  const items = screen.getAllByRole("listitem");
  expect(items[0].textContent).toMatch(/Sent.*Time not known.*Next reset.*Not observed/);
  expect(items[0].textContent).not.toMatch(/reset observed/);
  expect(items[1].textContent).toMatch(/In progress/);
  expect(items[2].textContent).toMatch(/Failed/);
  expect(items[3].textContent).toMatch(/Blocked/);
});

it("filters in the host and starts again at the first page", async () => {
  answers.activity = () => ({ rows: rows(), more: true });
  await openActivity();
  const user = userEvent.setup();
  await user.click(button("Show more"));
  await waitFor(() => expect(calls("activity").at(-1).limit).toBe(100));
  await user.selectOptions(screen.getByRole("combobox", { name: "Provider" }), "Codex");
  await user.selectOptions(screen.getByRole("combobox", { name: "Result" }), "Skipped");
  await user.type(screen.getByLabelText("From workday"), "2026-01-02");
  const filter = { provider: "codex", outcome: "skipped", from: "2026-01-02", until: null };
  await waitFor(() => expect(calls("activity").at(-1)).toEqual({ filter, limit: 50 }));
  answers.activity = () => ({ rows: [], more: false });
  await act(async () => events.scheduler());
  await screen.findByText("Nothing matches this filter.");
  await user.click(button("Clear filter"));
  // Without a filter there is nothing at all.
  await screen.findByRole("heading", { name: "No activity" });
});

it("ignores an answer to an earlier filter", async () => {
  await openActivity();
  let late!: (value: unknown) => void;
  answers.activity = ({ filter }) => filter.outcome ? { rows: [], more: false } : new Promise(resolve => { late = resolve; });
  await act(async () => events.scheduler());
  await userEvent.selectOptions(screen.getByRole("combobox", { name: "Result" }), "Failed");
  await screen.findByText("Nothing matches this filter.");
  await act(async () => late(activity));
  screen.getByText("Nothing matches this filter.");
});

it("says when activity can’t be read instead of that there is none", async () => {
  answers.activity = refuse;
  await openActivity();
  expect((await screen.findByRole("alert")).textContent).toMatch(/couldn’t be read/);
  expect(screen.queryByText("No activity")).toBeNull();
});

function withReminder(on: boolean, reminder: NonNullable<ReturnType<typeof schedulesV1.parse>["subscriptions"][0]["saved"]>["reminder"]) {
  const view = schedulesV1.parse(structuredClone(fixtures.ready));
  view.subscriptions.length = 1;
  view.subscriptions[0].form.reminder = on;
  view.subscriptions[0].saved!.reminder = reminder;
  answers.schedules = () => view;
}

it.each([
  [true, { on: true, next: reminders.notices[0].at, why: null }, /07:00/],
  [true, { on: true, next: null, why: { reason: "It wouldn't help.", instead: "Nothing to do." } }, /None planned.*It wouldn't help/],
  [true, null, /None until the schedule is complete/],
  [false, { on: false, next: reminders.notices[0].at, why: null }, /^Off$/],
])("shows the next reminder on both pages", async (on, reminder, text) => {
  withReminder(on, reminder);
  await openActivity();
  expect(screen.getByText("Next reminder").nextElementSibling!.textContent).toMatch(text);
  expect(screen.getByText("Next possible request").nextElementSibling!.textContent).toMatch(/isn’t sent while automatic sending is off/);
  cleanup();
  render(<Schedules empty={null} />);
  expect((await screen.findByText("Reminder")).nextElementSibling!.textContent).toMatch(text);
});

it("shows a reminder in the app until it is dismissed", async () => {
  answers.notices = () => [];
  render(<Notices />);
  await waitFor(() => expect(calls("notices")).toHaveLength(1));
  const [notice] = reminders.notices;
  answers.notices = () => [{ ...notice, handed: false }];
  await act(async () => events.reminders());
  expect(screen.getByRole("status").textContent).toMatch(/Codex.*07:00.*UTC.*didn’t take this/);
  answers.dismiss_notice = () => [];
  await userEvent.click(button(/^Dismiss/));
  expect(calls("dismiss_notice")).toEqual([{ number: notice.number }]);
  await waitFor(() => expect(screen.queryByRole("button")).toBeNull());
});

it.each([
  ["denied", /Your system blocks notifications/],
  ["unknown", /can’t see whether/],
  ["no_service", /Nothing on this computer shows notifications/],
])("tells %s notifications apart", async (access, text) => {
  answers.reminder_choices = () => ({ ...reminders.choices, access });
  render(<Reminders />);
  expect((await screen.findByText(text)).textContent).toMatch(/also appear inside the app/);
  answers.try_notification = () => access !== "no_service";
  expect(calls("try_notification")).toHaveLength(0);
  await userEvent.click(button("Send a test notification"));
  await screen.findByText(access === "no_service" ? /didn’t take it/ : /handed to your system.*If you don’t see it/);
});

it("saves quiet hours and details only as confirmed by the host", async () => {
  const user = userEvent.setup();
  render(<Reminders />);
  await user.click(await screen.findByRole("checkbox", { name: "Quiet hours" }));
  await user.click(screen.getByRole("checkbox", { name: /Name the CLI/ }));
  const until = screen.getByLabelText("To");
  await user.clear(until);
  await user.click(button("Save"));
  expect((await screen.findByRole("alert")).textContent).toMatch(/two different times/);
  expect(calls("choose_reminders")).toEqual([]);
  await user.type(until, "06:30");
  answers.choose_reminders = refuse;
  await user.click(button("Save"));
  expect((await screen.findByRole("alert")).textContent).toMatch(/couldn’t be saved/);
  answers.choose_reminders = ({ chosen }) => ({ ...reminders.choices, ...chosen });
  await user.click(button("Save"));
  await screen.findByText("Saved.");
  expect(calls("choose_reminders").at(-1)).toEqual({ chosen: { quiet: ["22:00", "06:30"], details: true } });
});

it("clears history only after a confirmation that says what stays", async () => {
  const user = userEvent.setup();
  answers.clear_history = () => true;
  render(<History />);
  await user.click(await screen.findByRole("button", { name: "Clear history…" }));
  const panel = screen.getByRole("group", { name: "Clear history" });
  expect(panel.textContent).toMatch(/can’t be undone.*schedules, settings and sign-ins stay.*requests under Activity/);
  await user.click(button("Cancel"));
  expect(calls("clear_history")).toEqual([]);
  await user.click(button("Clear history…"));
  await user.click(button("Clear history"));
  await screen.findByText("The history was cleared.");
  expect(calls("clear_history")).toHaveLength(1);
});

it("keeps the old retention when it can’t be saved", async () => {
  const user = userEvent.setup();
  answers.reminder_choices = () => ({ ...reminders.choices, retention_days: 45 });
  answers.keep_history = () => false;
  render(<History />);
  const select = await screen.findByRole<HTMLSelectElement>("combobox");
  expect(select.value).toBe("45");
  await user.selectOptions(select, "7 days");
  await screen.findByRole("alert");
  expect(select.value).toBe("45");
  answers.keep_history = () => true;
  await user.selectOptions(select, "7 days");
  await screen.findByText("Saved.");
  expect(select.value).toBe("7");
  expect(calls("keep_history")).toEqual([{ days: 7 }, { days: 7 }]);
});

it("saves only a report that was shown, and sends its text nowhere", async () => {
  const user = userEvent.setup();
  answers.report = () => "MilkMySub diagnostics\nRequests: 0\n";
  answers.save_report = () => false;
  render(<Report />);
  expect(screen.queryByRole("button", { name: /Save as/ })).toBeNull();
  expect(commands()).toEqual(new Set());
  await user.click(button("Show the report"));
  expect((await screen.findByLabelText("Report")).textContent).toBe("MilkMySub diagnostics\nRequests: 0\n");
  // Cancelled in the dialog.
  await user.click(button("Save as a file…"));
  await waitFor(() => expect(button("Save as a file…").getAttribute("aria-disabled")).toBe("false"));
  expect(screen.queryByText("The report was saved.")).toBeNull();
  answers.save_report = () => true;
  await user.click(button("Save as a file…"));
  await screen.findByText("The report was saved.");
  answers.save_report = refuse;
  await user.click(button("Save as a file…"));
  await screen.findByRole("alert");
  expect(calls("save_report")).toEqual([undefined, undefined, undefined]);
});
