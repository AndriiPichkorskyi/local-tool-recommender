/**
 * File overview: Runs a lightweight frontend IPC smoke check against core backend commands.
 */

import { getDetectedApplications, getOsInfo, getScanDiagnostics } from "./tauri";
import type { OsInfo } from "../types/ipc";

export type IpcSmokeCheckResult = {
  diagnosticDetectedApplicationsCount: number;
  osInfo: OsInfo;
  persistedDetectedApplicationsCount: number;
};

/**
 * Development-only IPC smoke check that verifies read-only production IPC wiring.
 */
export async function runIpcSmokeCheck(): Promise<IpcSmokeCheckResult | null> {
  if (!import.meta.env.DEV) {
    return null;
  }

  const osInfo = await getOsInfo();
  const persistedDetectedApplications = await getDetectedApplications();
  const scanDiagnostics = await getScanDiagnostics();

  console.info("[ipc smoke check] get_os_info", osInfo);
  console.info("[ipc smoke check] get_detected_applications", persistedDetectedApplications);
  console.info("[ipc smoke check] get_scan_diagnostics", scanDiagnostics);

  return {
    diagnosticDetectedApplicationsCount: scanDiagnostics.detectedApplicationCount,
    osInfo,
    persistedDetectedApplicationsCount: persistedDetectedApplications.length,
  };
}
