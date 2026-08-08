import { invoke } from "@tauri-apps/api/core";
import type { OsInfo, PersistedDetectedApplication, ScanDiagnostics } from "../types/ipc";

/**
 * Reads basic OS metadata from the Rust backend through Tauri IPC.
 */
export function getOsInfo(): Promise<OsInfo> {
  return invoke<OsInfo>("get_os_info");
}

/**
 * Reads persisted detected applications from SQLite through Tauri IPC.
 */
export function getDetectedApplications(): Promise<PersistedDetectedApplication[]> {
  return invoke<PersistedDetectedApplication[]>("get_detected_applications");
}

/**
 * Reads aggregated persisted scan diagnostics without starting a new scan.
 */
export function getScanDiagnostics(): Promise<ScanDiagnostics> {
  return invoke<ScanDiagnostics>("get_scan_diagnostics");
}

/**
 * Reads fresh-enough device analysis from SQLite or refreshes it in Rust when needed.
 */
export function ensureDeviceAnalysis(): Promise<ScanDiagnostics> {
  return invoke<ScanDiagnostics>("ensure_device_analysis");
}

/**
 * Forces the Rust device-analysis pipeline to rescan before returning diagnostics.
 */
export function forceDeviceAnalysisRescan(): Promise<ScanDiagnostics> {
  return invoke<ScanDiagnostics>("force_device_analysis_rescan");
}
