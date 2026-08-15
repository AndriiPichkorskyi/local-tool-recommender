// @ts-check

/**
 * File overview: Maps backend Device Knowledge state into user-facing status presentation.
 */

/** @typedef {import("../../types/ipc").DeviceKnowledgeDiagnostic} DeviceKnowledgeDiagnostic */
/** @typedef {import("../../types/ipc").ScanDiagnostics} ScanDiagnostics */

/**
 * @typedef {Object} ProductDeviceKnowledgePresentation
 * @property {"scanningApplications" | "collectingKnowledge" | "analyzingDocumentation" | "ready" | "partial" | "localAiUnavailable" | "error"} state
 * @property {string} title
 * @property {string} message
 * @property {string | null} detail
 * @property {"busy" | "ready" | "partial" | "localAiUnavailable" | "error"} tone
 * @property {boolean} isBusy
 * @property {boolean} shouldPoll
 * @property {boolean} showLocalAiSetup
 * @property {boolean} showStopAnalysis
 * @property {boolean} showContinueAnalysis
 */

/**
 * @param {DeviceKnowledgeDiagnostic} deviceKnowledge
 */
export function deviceKnowledgeStatusPresentation(deviceKnowledge) {
  const summary = deviceKnowledge.lastSummary;
  const detail = analysisSummaryDetail(summary);

  if (deviceKnowledge.enrichmentStatus === "scheduled") {
    return {
      description: deviceKnowledge.reason ?? "Local AI enrichment is queued.",
      detail,
      label: "Indexing",
      shouldPoll: true,
      tone: "indexing",
    };
  }

  if (deviceKnowledge.enrichmentStatus === "running") {
    return {
      description: deviceKnowledge.reason ?? "Local AI enrichment is running in the background.",
      detail,
      label: "Indexing",
      shouldPoll: true,
      tone: "indexing",
    };
  }

  if (deviceKnowledge.enrichmentStatus === "degraded") {
    return {
      description:
        deviceKnowledge.reason ??
        "Local AI enrichment is unavailable; keyword-supported tasks remain usable.",
      detail,
      label: "Partial",
      shouldPoll: false,
      tone: "partial",
    };
  }

  if (deviceKnowledge.enrichmentStatus === "cancelled") {
    return {
      description:
        deviceKnowledge.reason ??
        "Analysis was stopped; completed Device Knowledge remains usable.",
      detail: stoppedAnalysisDetail(summary) ?? detail,
      label: "Stopped",
      shouldPoll: false,
      tone: "partial",
    };
  }

  if (deviceKnowledge.enrichmentStatus === "failed") {
    return {
      description:
        deviceKnowledge.reason ??
        "Local AI enrichment failed; base Device Knowledge remains usable.",
      detail,
      label: "Failed",
      shouldPoll: false,
      tone: "failed",
    };
  }

  return {
    description: deviceKnowledge.reason ?? "Device Knowledge is ready.",
    detail,
    label: "Ready",
    shouldPoll: false,
    tone: "ready",
  };
}

/**
 * Product-facing readiness copy for the command palette surface.
 *
 * @param {{ activityStatus?: "loading" | "ready" | "rescanning" | "analyzing" | "failed", diagnostics: ScanDiagnostics | null, isLoading?: boolean, errorMessage?: string }} input
 * @returns {ProductDeviceKnowledgePresentation}
 */
export function productDeviceKnowledgeStatusPresentation({
  activityStatus = "ready",
  diagnostics,
  isLoading = false,
  errorMessage = "",
}) {
  if (!diagnostics) {
    if (errorMessage) {
      return productErrorPresentation();
    }

    return {
      state: "scanningApplications",
      title: "Checking installed applications",
      message: "Preparing local app knowledge in the background.",
      detail: "You can still search for keyword-supported tasks.",
      tone: "busy",
      isBusy: true,
      shouldPoll: isLoading,
      showLocalAiSetup: false,
      showStopAnalysis: false,
      showContinueAnalysis: false,
    };
  }

  if (activityStatus === "failed" && errorMessage) {
    return productErrorPresentation();
  }

  if (
    activityStatus === "analyzing" &&
    diagnostics.deviceKnowledge.enrichmentStatus !== "cancelled"
  ) {
    return analyzingDocumentationPresentation(diagnostics.deviceKnowledge);
  }

  if (
    activityStatus === "rescanning" &&
    diagnostics.deviceAnalysisPhase.phase !== "collectingKnowledge"
  ) {
    return {
      state: "scanningApplications",
      title: "Checking installed applications",
      message: "Refreshing the local app inventory.",
      detail: "Basic keyword-supported recommendations stay available while this runs.",
      tone: "busy",
      isBusy: true,
      shouldPoll: true,
      showLocalAiSetup: false,
      showStopAnalysis: false,
      showContinueAnalysis: false,
    };
  }

  if (diagnostics.refreshError || diagnostics.deviceAnalysisPhase.phase === "failed") {
    return productErrorPresentation();
  }

  if (diagnostics.deviceAnalysisPhase.phase === "scanningApplications") {
    return {
      state: "scanningApplications",
      title: "Checking installed applications",
      message: "Looking for local apps before updating Device Knowledge.",
      detail: "Basic keyword-supported recommendations stay available while this runs.",
      tone: "busy",
      isBusy: true,
      shouldPoll: true,
      showLocalAiSetup: false,
      showStopAnalysis: false,
      showContinueAnalysis: false,
    };
  }

  if (diagnostics.deviceAnalysisPhase.phase === "collectingKnowledge") {
    return {
      state: "collectingKnowledge",
      title: "Collecting local app knowledge",
      message: "Reading app metadata and local documentation for changed applications.",
      detail: "You can keep searching while Device Knowledge catches up.",
      tone: "busy",
      isBusy: true,
      shouldPoll: true,
      showLocalAiSetup: false,
      showStopAnalysis: false,
      showContinueAnalysis: false,
    };
  }

  if (
    diagnostics.deviceKnowledge.enrichmentStatus === "scheduled" ||
    diagnostics.deviceKnowledge.enrichmentStatus === "running"
  ) {
    return analyzingDocumentationPresentation(diagnostics.deviceKnowledge);
  }

  if (diagnostics.deviceKnowledge.enrichmentStatus === "cancelled") {
    return {
      state: "partial",
      title: "Device Knowledge partially ready",
      message: "Analysis was stopped.",
      detail:
        stoppedAnalysisDetail(diagnostics.deviceKnowledge.lastSummary) ??
        "Completed local knowledge remains usable.",
      tone: "partial",
      isBusy: false,
      shouldPoll: false,
      showLocalAiSetup: false,
      showStopAnalysis: false,
      showContinueAnalysis: true,
    };
  }

  if (diagnostics.deviceKnowledge.enrichmentStatus === "failed") {
    return productErrorPresentation();
  }

  if (
    diagnostics.deviceKnowledge.enrichmentStatus === "degraded" &&
    reasonLooksLikeLocalAiUnavailable(diagnostics.deviceKnowledge.reason)
  ) {
    return {
      state: "localAiUnavailable",
      title: "Device Knowledge partially ready",
      message: "Local AI is unavailable, so capability coverage is limited.",
      detail: "Keyword-supported tasks and existing local knowledge remain usable.",
      tone: "localAiUnavailable",
      isBusy: false,
      shouldPoll: false,
      showLocalAiSetup: true,
      showStopAnalysis: false,
      showContinueAnalysis: false,
    };
  }

  if (
    diagnostics.deviceKnowledge.enrichmentStatus === "degraded" ||
    diagnostics.deviceKnowledge.completeness === "partial"
  ) {
    return {
      state: "partial",
      title: "Device Knowledge partially ready",
      message: "Some local capability coverage is still incomplete.",
      detail: "Keyword-supported tasks and existing local knowledge remain usable.",
      tone: "partial",
      isBusy: false,
      shouldPoll: false,
      showLocalAiSetup: false,
      showStopAnalysis: false,
      showContinueAnalysis: false,
    };
  }

  return {
    state: "ready",
    title: "Device Knowledge ready",
    message: "Local app knowledge is up to date.",
    detail: diagnostics.deviceKnowledge.reason ?? null,
    tone: "ready",
    isBusy: false,
    shouldPoll: false,
    showLocalAiSetup: false,
    showStopAnalysis: false,
    showContinueAnalysis: false,
  };
}

/**
 * @param {DeviceKnowledgeDiagnostic} deviceKnowledge
 * @returns {ProductDeviceKnowledgePresentation}
 */
function analyzingDocumentationPresentation(deviceKnowledge) {
  return {
    state: "analyzingDocumentation",
    title: "Basic recommendations are ready",
    message:
      deviceKnowledge?.reason === "Stopping Local AI documentation analysis."
        ? "Stopping Local AI documentation analysis."
        : "Local AI is analyzing documentation in the background.",
    detail:
      analysisProgressDetail(deviceKnowledge?.lastSummary) ??
      "Search remains usable; capability coverage improves as analysis finishes.",
    tone: "busy",
    isBusy: true,
    shouldPoll: true,
    showLocalAiSetup: false,
    showStopAnalysis: true,
    showContinueAnalysis: false,
  };
}

/**
 * @returns {ProductDeviceKnowledgePresentation}
 */
function productErrorPresentation() {
  return {
    state: "error",
    title: "Could not update Device Knowledge",
    message: "Previously indexed recommendations may still be available.",
    detail: "Try again from Device analysis when you are ready.",
    tone: "error",
    isBusy: false,
    shouldPoll: false,
    showLocalAiSetup: false,
    showStopAnalysis: false,
    showContinueAnalysis: false,
  };
}

/**
 * @param {import("../../types/ipc").CapabilityAnalysisSummary | null | undefined} summary
 */
function analysisSummaryDetail(summary) {
  if (!summary) {
    return null;
  }

  return `Sources ${summary.sourcesConsidered}: analyzed ${summary.sourcesAnalyzed}, reused ${summary.sourcesSkipped}, failed ${summary.sourcesFailed}, chunks ${summary.documentChunksIndexed ?? 0}, evidence ${summary.evidenceRecords}.`;
}

/**
 * @param {import("../../types/ipc").CapabilityAnalysisSummary | null | undefined} summary
 */
function analysisProgressDetail(summary) {
  if (!summary || summary.sourcesConsidered === 0) {
    return null;
  }

  return `Analyzing application capabilities - ${completedSourceCount(summary)} / ${summary.sourcesConsidered} sources, ${summary.documentChunksAnalyzed ?? 0} chunks.`;
}

/**
 * @param {import("../../types/ipc").CapabilityAnalysisSummary | null | undefined} summary
 */
function stoppedAnalysisDetail(summary) {
  if (!summary || summary.sourcesConsidered === 0) {
    return null;
  }

  return `Analysis stopped after ${completedSourceCount(summary)} / ${summary.sourcesConsidered} sources.`;
}

/**
 * @param {import("../../types/ipc").CapabilityAnalysisSummary} summary
 */
function completedSourceCount(summary) {
  return summary.sourcesAnalyzed + summary.sourcesSkipped + summary.sourcesFailed;
}

/**
 * @param {string | null} reason
 */
function reasonLooksLikeLocalAiUnavailable(reason) {
  if (!reason) {
    return false;
  }

  const lowerReason = reason.toLowerCase();

  return (
    lowerReason.includes("local ai") ||
    lowerReason.includes("ollama") ||
    lowerReason.includes("provider") ||
    lowerReason.includes("model") ||
    lowerReason.includes("embedding") ||
    lowerReason.includes("unavailable")
  );
}
