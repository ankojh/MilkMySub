import { invoke } from "@tauri-apps/api/core";
import { TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { z } from "zod";
import { checkedV1, type CheckedV1 } from "./contracts";

const storageProblem = z.enum(["newer_version", "locked", "disk_full", "damaged", "inaccessible"]);
export type StorageProblem = z.infer<typeof storageProblem>;

/** Null means local storage is open. */
export async function readStorageProblem(): Promise<StorageProblem | null> {
  return storageProblem.nullable().parse(await invoke("storage_status"));
}

/** Runs the installed Codex. It sends no prompt. */
export async function checkCodex(): Promise<CheckedV1> {
  return checkedV1.parse(await invoke("codex_account"));
}

export async function readVersion(): Promise<string> {
  const value = await invoke<string>("app_version");
  if (typeof value !== "string" || !value.trim()) throw Error("Missing version");
  return value;
}

export async function onFocus(retry: () => void) {
  return getCurrentWindow().listen<void>(TauriEvent.WINDOW_FOCUS, retry);
}
