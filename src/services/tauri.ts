import { invoke } from "@tauri-apps/api/core";
import type {
  MockApplication,
  MockRecommendation,
  OsInfo,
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
 * Reads mock recommendation data through Tauri IPC.
 */
export function getMockRecommendations(): Promise<MockRecommendation[]> {
  return invoke<MockRecommendation[]>("get_mock_recommendations");
}
