import { invoke } from "@tauri-apps/api/core";
import type {
  DetectedApplicationMatch,
  DiscoveredApplication,
  MockApplication,
  MockRecommendation,
  OsInfo,
  TestRecommendation,
} from "../types/ipc";

/**
 * Reads basic OS metadata from the Rust backend through Tauri IPC.
 */
export function getOsInfo(): Promise<OsInfo> {
  return invoke<OsInfo>("get_os_info");
}

/**
 * Reads mock application data through Tauri IPC.
 */
export function getMockApplications(): Promise<MockApplication[]> {
  return invoke<MockApplication[]>("get_mock_applications");
}

/**
 * Scans locally installed applications through the current Rust platform adapter.
 */
export function scanInstalledApplications(): Promise<DiscoveredApplication[]> {
  return invoke<DiscoveredApplication[]>("scan_installed_applications");
}

/**
 * Matches locally discovered applications against the curated SQLite catalog.
 */
export function matchInstalledApplications(): Promise<DetectedApplicationMatch[]> {
  return invoke<DetectedApplicationMatch[]>("match_installed_applications");
}

/**
 * Reads mock recommendation data through Tauri IPC.
 */
export function getMockRecommendations(): Promise<MockRecommendation[]> {
  return invoke<MockRecommendation[]>("get_mock_recommendations");
}

/**
 * Reads database-backed test recommendations for a capability through Tauri IPC.
 */
export function getTestRecommendations(
  capabilityId: string,
  platform?: string,
): Promise<TestRecommendation[]> {
  return invoke<TestRecommendation[]>("get_test_recommendations", {
    capabilityId,
    platform,
  });
}
