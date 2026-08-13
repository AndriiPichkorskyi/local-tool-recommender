// @ts-check

/** @typedef {import("../../types/ipc").DeviceKnowledgeDiagnostic} DeviceKnowledgeDiagnostic */

/**
 * @param {DeviceKnowledgeDiagnostic} deviceKnowledge
 */
export function deviceKnowledgeStatusPresentation(deviceKnowledge) {
  const summary = deviceKnowledge.lastSummary;
  const detail = summary
    ? `Sources ${summary.sourcesConsidered}: analyzed ${summary.sourcesAnalyzed}, reused ${summary.sourcesSkipped}, failed ${summary.sourcesFailed}, evidence ${summary.evidenceRecords}.`
    : null;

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
