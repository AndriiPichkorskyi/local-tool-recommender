import {
  getMockApplications,
  getMockRecommendations,
  getOsInfo,
} from "./tauri";
import type { OsInfo } from "../types/ipc";

export type IpcSmokeCheckResult = {
  applicationsCount: number;
  osInfo: OsInfo;
  recommendationsCount: number;
};

/**
 * Development-only IPC smoke check that verifies React can receive all command responses.
 */
export async function runIpcSmokeCheck(): Promise<IpcSmokeCheckResult | null> {
  if (!import.meta.env.DEV) {
    return null;
  }

  const [osInfo, applications, recommendations] = await Promise.all([
    getOsInfo(),
    getMockApplications(),
    getMockRecommendations(),
  ]);

  console.info("[ipc smoke check] get_os_info", osInfo);
  console.info("[ipc smoke check] get_mock_applications", applications);
  console.info("[ipc smoke check] get_mock_recommendations", recommendations);

  return {
    applicationsCount: applications.length,
    osInfo,
    recommendationsCount: recommendations.length,
  };
}
