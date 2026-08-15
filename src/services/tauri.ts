/**
 * File overview: Wraps typed Tauri IPC calls used by frontend features.
 */

import { invoke } from "@tauri-apps/api/core";
import type {
  IpcError,
  LocalModelRuntimeStatus,
  OsInfo,
  PersistedDetectedApplication,
  RankedRecommendation,
  RecommendationCandidate,
  RecommendationPipelineResult,
  ScanDiagnostics,
} from "../types/ipc";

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

/**
 * Resolves detected local candidate tools for an already-known capability ID.
 */
export function resolveRecommendationCandidates(
  capabilityId: string,
): Promise<RecommendationCandidate[]> {
  return invoke<RecommendationCandidate[]>("resolve_recommendation_candidates", { capabilityId });
}

/**
 * Resolves and ranks up to three detected local recommendations for a known capability ID.
 */
export function rankRecommendationsForCapability(
  capabilityId: string,
): Promise<RankedRecommendation[]> {
  return invoke<RankedRecommendation[]>("rank_recommendations_for_capability", { capabilityId });
}

/**
 * Runs the complete backend recommendation pipeline for a raw natural-language query.
 */
export function getRecommendationsForQuery(query: string): Promise<RecommendationPipelineResult> {
  return invoke<RecommendationPipelineResult>("get_recommendations_for_query", { query });
}

/**
 * Reads optional local model runtime status from the Rust backend.
 */
export function getLocalModelRuntimeStatus(): Promise<LocalModelRuntimeStatus> {
  return invoke<LocalModelRuntimeStatus>("get_local_model_runtime_status");
}

/**
 * Persists an already-installed evaluated local intent model selection.
 */
export function selectLocalIntentModel(modelId: string): Promise<LocalModelRuntimeStatus> {
  return invoke<LocalModelRuntimeStatus>("select_local_intent_model", { modelId });
}

/**
 * Explicitly pulls an evaluated local intent model through the backend provider.
 */
export function pullLocalIntentModel(modelId: string): Promise<LocalModelRuntimeStatus> {
  return invoke<LocalModelRuntimeStatus>("pull_local_intent_model", { modelId });
}

/**
 * Explicitly pulls the selected local embedding model through the backend provider.
 */
export function pullLocalEmbeddingModel(): Promise<LocalModelRuntimeStatus> {
  return invoke<LocalModelRuntimeStatus>("pull_local_embedding_model");
}

/**
 * Schedules bounded local-AI documentation capability analysis in the backend.
 * The backend treats this value as the per-batch source size.
 */
export function analyzeDynamicCapabilities(batchSize = 8): Promise<ScanDiagnostics> {
  return invoke<ScanDiagnostics>("analyze_dynamic_capabilities", {
    maxSources: batchSize,
  });
}

/**
 * Requests backend-owned cancellation of the active Local AI Device Knowledge enrichment run.
 */
export function stopLocalAiEnrichment(): Promise<ScanDiagnostics> {
  return invoke<ScanDiagnostics>("stop_local_ai_enrichment");
}

/**
 * Formats structured Tauri IPC errors and ordinary JavaScript errors for UI states.
 */
export function formatTauriError(error: unknown): string {
  if (isIpcError(error)) {
    return error.message;
  }

  if (error instanceof Error) {
    return error.message;
  }

  if (typeof error === "string") {
    return error;
  }

  return "Unknown IPC error";
}

function isIpcError(error: unknown): error is IpcError {
  if (!error || typeof error !== "object") {
    return false;
  }

  return "message" in error && typeof error.message === "string";
}
