// @vitest-environment jsdom
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import fixtures from "../fixtures/queue-v1.json";
import { queuePackageV1, queueResultV1, queueV1, type QueueV1 } from "./contracts";
import { Queue, QueueSettings } from "./Queue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}), TauriEvent: {} }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ listen: async () => () => {} }) }));

let shown: QueueV1;
let answers: Record<string, (args: any) => unknown>;
const view = (name: "off" | "ready" | "shipped" | "running" | "ended", edit: (view: QueueV1) => void = () => {}) => {
  const parsed = queueV1.parse(structuredClone(fixtures[name]));
  edit(parsed);
  return parsed;
};
const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === command).map(([, args]) => args as any);
const button = (name: string | RegExp) => screen.getByRole("button", { name });

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  answers = { queue: () => shown, preview_queue_task: () => fixtures.package };
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (!answers[command]) throw Error(command);
    return answers[command](args);
  });
});
afterEach(cleanup);

it("reads what the host writes", () => {
  for (const name of ["off", "ready", "shipped", "running", "ended"] as const) expect(queueV1.parse(fixtures[name])).toEqual(fixtures[name]);
  expect(queuePackageV1.parse(fixtures.package)).toEqual(fixtures.package);
  expect(queueResultV1.parse(fixtures.result)).toEqual(fixtures.result);
});

it("is off, asks for its own consent and explains the weekly allowance", async () => {
  shown = view("off");
  const { container } = render(<Queue />);
  await waitFor(() => expect(calls("queue")).toHaveLength(1));
  expect(container.textContent).toBe("");
  cleanup();

  const user = userEvent.setup();
  render(<QueueSettings />);
  await screen.findByText("The task queue is off.");
  expect(screen.queryByRole("form")).toBeNull();
  await user.click(button("Set up the task queue…"));
  const ask = screen.getByRole("group", { name: "Switch on the task queue" });
  expect(ask.textContent).toMatch(/weekly or monthly allowance, even if the short limit resets soon/);
  expect(ask.textContent).toMatch(/only for the queue/);
  expect(ask.textContent).toMatch(/only while you are away.*cannot give that back/);
  expect(calls("switch_queue")).toEqual([]);
  answers.switch_queue = () => shown = view("ready");
  await user.click(button("Switch on the task queue"));
  expect(calls("switch_queue")).toEqual([{ on: true }]);
  await screen.findByText("The task queue is on.");
  const [reset] = screen.getAllByRole("textbox");
  await user.clear(reset);
  answers.set_queue_limits = () => Promise.reject({ problems: [{ field: "reset_minutes", text: "Enter whole minutes, from 1 to 1440." }] });
  await user.click(button("Save limits"));
  expect((await screen.findByRole("alert")).textContent).toMatch(/whole minutes/);
  expect(reset.getAttribute("aria-invalid")).toBe("true");
});

it("shows every missing signal and approves only the text that was shown", async () => {
  shown = view("shipped", view => { view.tasks[0].approved = false; });
  const user = userEvent.setup();
  render(<Queue />);
  await screen.findByText("No task can run now");
  const task = screen.getByRole("listitem", { name: /one\.diff/ });
  within(task).getByText(/cannot tell whether you are away/);
  within(task).getByText(/no confirmed limit/);
  await user.click(within(task).getByRole("button", { name: "Read and approve…" }));
  expect((await within(task).findByLabelText("Data to send")).textContent).toBe(fixtures.package.text);
  expect(calls("approve_queue_task")).toEqual([]);
  answers.approve_queue_task = () => Promise.reject("outdated");
  await user.click(within(task).getByRole("button", { name: "Approve this task" }));
  expect(calls("approve_queue_task")).toEqual([{ id: 1, digest: fixtures.package.digest }]);
  expect((await within(task).findByRole("alert")).textContent).toMatch(/changed in the meantime/);
  // The old text is gone, so it has to be read again.
  expect(within(task).queryByLabelText("Data to send")).toBeNull();
});

it("names the first task, and changes the order and the state", async () => {
  shown = view("ready");
  const user = userEvent.setup();
  render(<Queue />);
  await screen.findByText("Next: Review a diff, one.diff");
  const task = (name: RegExp) => within(screen.getByRole("listitem", { name }));
  answers.change_queue_task = ({ action }) => view("ready", view => {
    if (action === "up") { view.tasks.reverse(); view.first = 2; }
    if (action === "remove") view.tasks.shift();
  });
  await user.click(task(/one/).getByRole("button", { name: "Move up" }));
  expect(calls("change_queue_task")).toEqual([]);
  await user.click(task(/two/).getByRole("button", { name: "Move up" }));
  await screen.findByText("Next: Summarize a test report, two.txt");
  for (const name of ["Pause", "Cancel task", "Remove task and data"]) await user.click(task(/one/).getByRole("button", { name }));
  expect(calls("change_queue_task").map(({ id, action }) => [id, action])).toEqual([[2, "up"], [1, "pause"], [1, "cancel"], [1, "remove"]]);
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Task queue" }));
});

it("adds a task without a path and shows why a file is refused", async () => {
  shown = view("ready");
  const user = userEvent.setup();
  render(<Queue />);
  await user.click(await screen.findByRole("button", { name: "Add a task…" }));
  await user.click(button("Select a file…"));
  expect(screen.getByRole("alert").textContent).toBe("Choose a subscription.");
  await user.selectOptions(screen.getByLabelText("Subscription"), screen.getAllByRole("option", { name: /^Codex/ })[0]);
  answers.add_queue_task = () => Promise.reject({ problems: [{ field: "input", text: "This file is too large." }] });
  await user.click(button("Select a file…"));
  await screen.findByText("This file is too large.");
  expect(calls("add_queue_task")).toEqual([{ form: {
    kind: "review_diff", provider: "codex", pool: fixtures.ready.accounts[0].pool, minutes: "10",
  } }]);
});

it("shows a running task that can only be stopped or removed", async () => {
  shown = view("running");
  render(<Queue />);
  await screen.findByText("Running now: Review a diff, one.diff");
  const task = within(screen.getByRole("listitem", { name: /one\.diff/ }));
  expect(task.getAllByRole("button").map(button => button.textContent)).toEqual(["Stop task", "Remove task and data"]);
  answers.change_queue_task = () => shown;
  await userEvent.click(task.getByRole("button", { name: "Stop task" }));
  expect(calls("change_queue_task")).toEqual([{ id: 1, action: "cancel" }]);
});

it("shows a result only on request and as plain text", async () => {
  shown = view("ended");
  const text = "<img src=x onerror=alert(1)> [link](https://example.invalid) **bold**";
  answers.read_queue_result = () => ({ ...fixtures.result, text, cut: true });
  const user = userEvent.setup();
  render(<Queue />);
  const item = await screen.findByRole("listitem", { name: /one\.diff/ });
  const task = within(item);
  task.getByText("Done");
  expect(calls("read_queue_result")).toEqual([]);
  await user.click(task.getByRole("button", { name: "Show result" }));
  expect((await task.findByLabelText("Result")).textContent).toBe(text);
  expect(item.querySelector("pre *, img, a")).toBeNull();
  task.getByText(/did not keep the end/);
  await user.click(task.getByRole("button", { name: "Close" }));
  // It never runs again, so nothing offers that.
  for (const name of [/Approve/, "Edit", "Pause", "Resume", /Select another/]) expect(task.queryByRole("button", { name })).toBeNull();
  answers.change_queue_task = () => view("ended", view => { view.tasks[0].has_result = false; });
  await user.click(task.getByRole("button", { name: "Delete result" }));
  await waitFor(() => expect(task.queryByRole("button", { name: "Show result" })).toBeNull());
});

it("explains that a stop does not give allowance back", async () => {
  shown = view("ended", view => { Object.assign(view.tasks[0], { outcome: "uncertain", has_result: false }); });
  render(<Queue />);
  const task = within(await screen.findByRole("listitem", { name: /one\.diff/ }));
  task.getByText("Uncertain, may have been sent");
  task.getByText(/stop does not give that back.*never runs this task again/);
});
