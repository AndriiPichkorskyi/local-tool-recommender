import { invoke } from "@tauri-apps/api/core";
import type { OsInfo, PersistedDetectedApplication } from "../types/ipc";

/**
 * Reads basic OS metadata from the Rust backend through Tauri IPC.
 */
export function getOsInfo(): Promise<OsInfo> {
  return invoke<OsInfo>("get_os_info");
}

/**
 * Scans locally installed applications, syncs them into SQLite, and returns persisted state.
 */
export function syncDetectedApplications(): Promise<PersistedDetectedApplication[]> {
  return invoke<PersistedDetectedApplication[]>("sync_detected_applications");
}

/**
 * Reads persisted detected applications from SQLite through Tauri IPC.
 */
export function getDetectedApplications(): Promise<PersistedDetectedApplication[]> {
  return invoke<PersistedDetectedApplication[]>("get_detected_applications");
}
