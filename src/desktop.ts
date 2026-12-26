import { invoke } from "@tauri-apps/api/core";
import { TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { z } from "zod";

const storageProblem = z.enum(["newer_version", "locked", "disk_full", "damaged", "inaccessible"]);
export type StorageProblem = z.infer<typeof storageProblem>;

/** Null means local storage is open. */
export async function readStorageProblem(): Promise<StorageProblem | null> {
  return storageProblem.nullable().parse(await invoke("storage_status"));
}

export async function readVersion(): Promise<string> {
  const value = await invoke<string>("app_version");
  if (typeof value !== "string" || !value.trim()) throw Error("Missing version");
  return value;
}

export async function onFocus(retry: () => void) {
  return getCurrentWindow().listen<void>(TauriEvent.WINDOW_FOCUS, retry);
}
