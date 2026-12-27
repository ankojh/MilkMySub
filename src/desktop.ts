import { invoke } from "@tauri-apps/api/core";
import { listen, TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { z } from "zod";
import {
  activityV1, claudeV1, codexV1, decisionV1, installationsV1, noticesV1, notReadV1, openCodeV1, previewV1, queuePackageV1, queueResultV1, queueV1, refusedV1,
  reminderChoicesV1, scheduleRefusedV1,
  schedulesV1, setupStateV1, setupV1, subscriptionsV1, suggestionsV1, unusableV1,
  type ActivityV1, type ClaudeV1, type CodexV1, type InstallationsV1, type NoticesV1, type OpenCodeV1, type OutcomeV1,
  type PoolIdV1, type PreviewV1, type ProviderIdV1, type QueueLimitsV1, type QueuePackageV1, type QueueResultV1, type QueueTaskFormV1, type QueueV1, type ReminderChoicesV1, type ScheduleFormV1, type ScheduleRefusedV1, type SchedulesV1, type SetupStateV1, type SetupV1,
  type SubscriptionsV1, type SuggestionsV1, type UnusableV1,
} from "./contracts";

const storageProblem = z.enum(["newer_version", "locked", "disk_full", "damaged", "inaccessible"]);
export type StorageProblem = z.infer<typeof storageProblem>;

/** Null means local storage is open. */
export async function readStorageProblem(): Promise<StorageProblem | null> {
  return storageProblem.nullable().parse(await invoke("storage_status"));
}

/** When the provider can be read again, if a check failed because it asked for a pause. */
export function pausedUntil(error: unknown): string | null {
  return notReadV1.safeParse(error).data?.again_at ?? null;
}

/** Rejects without readable storage. */
export async function readSetup(): Promise<SetupStateV1> {
  return setupStateV1.parse(await invoke("setup_state"));
}

/** These two return whether the decision was saved. It holds until the app closes anyway. */
export async function finishSetup(): Promise<boolean> {
  return decisionV1.parse(await invoke("finish_setup")).saved;
}
export async function disconnect(provider: ProviderIdV1): Promise<boolean> {
  return decisionV1.parse(await invoke("disconnect_provider", { provider })).saved;
}

/** Asks each installed CLI for its version, unless it needs the user’s OK first. */
export async function readInstallations(provider: ProviderIdV1): Promise<InstallationsV1> {
  return installationsV1.parse(await invoke("provider_installations", { provider }));
}

/** Rejects with an `UnusableV1`, or null when the host failed. */
async function installation(command: string, args: Record<string, string>) {
  try {
    return await invoke(command, args);
  } catch (error) {
    throw unusableV1.nullable().catch(null).parse(error) satisfies UnusableV1 | null;
  }
}

/** Uses an installation from the list. Returns whether the choice was saved. */
export async function chooseInstallation(provider: ProviderIdV1, id: string): Promise<boolean> {
  return decisionV1.parse(await installation("choose_installation", { provider, installation: id })).saved;
}

/** Opens the system’s file picker. False when the user cancels it. */
export async function locateInstallation(provider: ProviderIdV1): Promise<boolean> {
  return z.boolean().parse(await installation("locate_installation", { provider }));
}

/** Opens a page in the browser. Returns its address when that failed. */
export async function openInstallPage(page: ProviderIdV1 | "node"): Promise<string | null> {
  try {
    await invoke("open_install_page", { page });
    return null;
  } catch (error) {
    return z.string().catch("").parse(error);
  }
}

/** Runs the installed Codex. It sends no prompt. */
export async function checkCodex(): Promise<CodexV1> {
  return codexV1.parse(await invoke("codex_account"));
}

/** Runs the installed Claude Code and looks at its status line. It sends no prompt. */
export async function checkClaude(): Promise<ClaudeV1 & { setup: SetupV1 }> {
  const checked = claudeV1.parse(await invoke("claude_account"));
  return { ...checked, setup: await readStatusLine() };
}

/** Looks at Claude Code’s settings. It runs nothing. */
export async function readStatusLine(): Promise<SetupV1> {
  return setupV1.parse(await invoke("claude_status_line"));
}

/** Runs the installed OpenCode. It sends no prompt. */
export async function checkOpenCode(): Promise<OpenCodeV1> {
  return openCodeV1.parse(await invoke("open_code_account"));
}

/** What is known now. It runs nothing. */
export async function readSubscriptions(): Promise<SubscriptionsV1> {
  return subscriptionsV1.parse(await invoke("subscriptions"));
}

/** Judges what is known now. It runs nothing and sends nothing. */
export async function readSuggestions(): Promise<SuggestionsV1> {
  return suggestionsV1.parse(await invoke("suggestions"));
}

/** Reads a provider again that was checked before. It sends no prompt. */
export async function refreshSubscription(provider: ProviderIdV1): Promise<SubscriptionsV1> {
  return subscriptionsV1.parse(await invoke("refresh_subscription", { provider }));
}

/** Passes on each change, except one that is older than what came before. */
export async function onSubscriptions(changed: (value: SubscriptionsV1) => void) {
  let last = -1;
  return listen<unknown>("subscriptions", ({ payload }) => {
    const value = subscriptionsV1.parse(payload);
    if (value.revision <= last) return;
    last = value.revision;
    changed(value);
  });
}

/** Changes Claude Code's settings if they are still the ones in `setup`. Rejects with a `RefusedV1`. */
export async function changeStatusLine(change: "add" | "remove", { shown }: SetupV1): Promise<void> {
  try {
    await invoke("change_claude_status_line", { change, shown });
  } catch (error) {
    throw refusedV1.catch("failed").parse(error);
  }
}

export async function readVersion(): Promise<string> {
  const value = await invoke<string>("app_version");
  if (typeof value !== "string" || !value.trim()) throw Error("Missing version");
  return value;
}

export async function onFocus(retry: () => void) {
  return getCurrentWindow().listen<void>(TauriEvent.WINDOW_FOCUS, retry);
}

const desktopStatus = z.object({
  paused: z.boolean(), saved: z.boolean(), can_hide: z.boolean(), close_to_tray: z.boolean(),
  login: z.boolean().nullable(), failed: z.boolean(), revision: z.number().int().nonnegative(),
});
export type DesktopStatus = z.infer<typeof desktopStatus>;
export type DesktopAction = "pause" | "resume" | { login: boolean } | { close_to_tray: boolean };

export async function desktopControl(action?: DesktopAction) {
  return desktopStatus.parse(await (action ? invoke("desktop_action", { action }) : invoke("desktop_status")));
}

export function onDesktopStatus(update: (status: DesktopStatus) => void) {
  return listen("desktop-status", event => {
    const status = desktopStatus.safeParse(event.payload);
    if (status.success) update(status.data);
  });
}

export const quit = () => invoke("quit");

/** Rejects with a `ScheduleRefusedV1`. Nothing that a schedule needs runs a CLI. */
async function schedule(command: string, args?: Record<string, unknown>) {
  try {
    return await invoke(command, args);
  } catch (error) {
    throw scheduleRefusedV1.catch("not_saved").parse(error) satisfies ScheduleRefusedV1;
  }
}
const changed = async (command: string, args?: Record<string, unknown>): Promise<SchedulesV1> =>
  schedulesV1.parse(await schedule(command, args));

export const readSchedules = () => changed("schedules");
export async function readTimeZones(): Promise<string[]> {
  return z.array(z.string()).parse(await invoke("time_zones"));
}
/** Saves nothing. */
export async function previewSchedule(pool: PoolIdV1, form: ScheduleFormV1, learn = false): Promise<PreviewV1> {
  return previewV1.parse(await schedule("preview_schedule", { pool, form, learn }));
}
/** `revision` is the one that was edited. Zero for a new schedule. */
export const saveSchedule = (pool: PoolIdV1, revision: number, form: ScheduleFormV1) =>
  changed("save_schedule", { pool, revision, form });
/** `first` is the time of the request that the user confirmed. */
export const enableSchedule = (pool: PoolIdV1, revision: number, first: string) =>
  changed("enable_schedule", { pool, revision, first });
/** Without a pool, all of them. */
export const disableSchedule = (pool: PoolIdV1 | null) => changed("disable_schedule", { pool });
/** Without a day it takes the skip back. */
export const skipRequest = (pool: PoolIdV1, revision: number, workDate: string | null) =>
  changed("skip_request", { pool, revision, workDate });

/** These reject with a `ScheduleRefusedV1` too. None of them runs a task or a CLI. */
const queue = async (command: string, args?: Record<string, unknown>): Promise<QueueV1> =>
  queueV1.parse(await schedule(command, args));

export const readQueue = () => queue("queue");
export const switchQueue = (on: boolean) => queue("switch_queue", { on });
export const setQueueLimits = (limits: QueueLimitsV1) => queue("set_queue_limits", { limits });
/** These two open the system’s file picker. Nothing changes when the user cancels it. */
export const addQueueTask = (form: QueueTaskFormV1) => queue("add_queue_task", { form });
export const replaceQueueInput = (id: number) => queue("replace_queue_input", { id });
export const editQueueTask = (id: number, form: QueueTaskFormV1) => queue("edit_queue_task", { id, form });
export async function previewQueueTask(id: number): Promise<QueuePackageV1> {
  return queuePackageV1.parse(await schedule("preview_queue_task", { id }));
}
/** The only call that gets what a model wrote. */
export async function readQueueResult(id: number): Promise<QueueResultV1> {
  return queueResultV1.parse(await schedule("read_queue_result", { id }));
}
/** `digest` is from the preview that the user has read. */
export const approveQueueTask = (id: number, digest: string) => queue("approve_queue_task", { id, digest });
export type QueueAction = "up" | "down" | "pause" | "resume" | "cancel" | "remove" | "delete_result";
export const changeQueueTask = (id: number, action: QueueAction) => queue("change_queue_task", { id, action });

/** Calls after everything that can change what the schedule page and Activity show. */
export async function onScheduleChange(look: () => void) {
  const names = ["subscriptions", "desktop-status", "scheduler", "reminders"];
  const stops = await Promise.all(names.map(name => listen(name, look)));
  return () => stops.forEach(stop => stop());
}

/** Dates are workdays, both included. */
export interface ActivityFilter {
  provider: ProviderIdV1 | null; outcome: OutcomeV1 | null; from: string | null; until: string | null;
}
/** Reads the ledger. It runs nothing. */
export async function readActivity(filter: ActivityFilter, limit: number): Promise<ActivityV1> {
  return activityV1.parse(await invoke("activity", { filter, limit }));
}

export async function readNotices(): Promise<NoticesV1> {
  return noticesV1.parse(await invoke("notices"));
}
/** Returns those that are left. */
export async function dismissNotice(number: number): Promise<NoticesV1> {
  return noticesV1.parse(await invoke("dismiss_notice", { number }));
}
export const onNotices = (look: () => void) => listen("reminders", look);

export async function readReminderChoices(): Promise<ReminderChoicesV1> {
  return reminderChoicesV1.parse(await invoke("reminder_choices"));
}
/** Rejects when nothing was saved. */
export async function chooseReminders(chosen: Pick<ReminderChoicesV1, "quiet" | "details">): Promise<ReminderChoicesV1> {
  return reminderChoicesV1.parse(await invoke("choose_reminders", { chosen }));
}
/** Whether the system took it. Nobody can tell whether it was seen. */
export async function tryNotification(): Promise<boolean> {
  return z.boolean().parse(await invoke("try_notification"));
}

/** These two return whether it was done. */
export async function keepHistory(days: number): Promise<boolean> {
  return z.boolean().parse(await invoke("keep_history", { days }));
}
export async function clearHistory(): Promise<boolean> {
  return z.boolean().parse(await invoke("clear_history"));
}

export async function readReport(): Promise<string> {
  return z.string().parse(await invoke("report"));
}
/** Saves the report that was read last to a file the user picks. False when they cancel. */
export async function saveReport(): Promise<boolean> {
  return z.boolean().parse(await invoke("save_report"));
}
