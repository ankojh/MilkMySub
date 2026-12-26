import { invoke } from "@tauri-apps/api/core";
import { listen, TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { z } from "zod";
import {
  claudeV1, codexV1, openCodeV1, refusedV1, setupV1, subscriptionsV1,
  type ClaudeV1, type CodexV1, type OpenCodeV1, type SetupV1, type SnapshotV1, type SubscriptionsV1,
} from "./contracts";

const storageProblem = z.enum(["newer_version", "locked", "disk_full", "damaged", "inaccessible"]);
export type StorageProblem = z.infer<typeof storageProblem>;

/** Null means local storage is open. */
export async function readStorageProblem(): Promise<StorageProblem | null> {
  return storageProblem.nullable().parse(await invoke("storage_status"));
}

/** Runs the installed Codex. It sends no prompt. */
export async function checkCodex(): Promise<CodexV1> {
  return codexV1.parse(await invoke("codex_account"));
}

/** Runs the installed Claude Code and looks at its status line. It sends no prompt. */
export async function checkClaude(): Promise<{ checked: ClaudeV1; setup: SetupV1 }> {
  const checked = claudeV1.parse(await invoke("claude_account"));
  return { checked, setup: setupV1.parse(await invoke("claude_status_line")) };
}

/** Runs the installed OpenCode. It sends no prompt. */
export async function checkOpenCode(): Promise<OpenCodeV1> {
  return openCodeV1.parse(await invoke("open_code_account"));
}

/** What is known now. It runs nothing. */
export async function readSubscriptions(): Promise<SubscriptionsV1> {
  return subscriptionsV1.parse(await invoke("subscriptions"));
}

/** Reads a provider again that was checked before. It sends no prompt. */
export async function refreshSubscription(provider: SnapshotV1["installation"]["provider"]): Promise<SubscriptionsV1> {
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
