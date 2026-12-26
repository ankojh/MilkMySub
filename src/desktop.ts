import { invoke } from "@tauri-apps/api/core";
import { TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

export async function readVersion(): Promise<string> {
  const value = await invoke<string>("app_version");
  if (typeof value !== "string" || !value.trim()) throw Error("Missing version");
  return value;
}

export async function onFocus(retry: () => void) {
  return getCurrentWindow().listen<void>(TauriEvent.WINDOW_FOCUS, retry);
}
