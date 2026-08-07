import { getDetectedApplications, getOsInfo } from "./tauri";
import type { OsInfo } from "../types/ipc";

export type IpcSmokeCheckResult = {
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

  console.info("[ipc smoke check] get_os_info", osInfo);
  console.info("[ipc smoke check] get_detected_applications", persistedDetectedApplications);

  return {
    osInfo,
    persistedDetectedApplicationsCount: persistedDetectedApplications.length,
  };
}
