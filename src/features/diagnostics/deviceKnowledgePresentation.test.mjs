/**
 * File overview: Tests frontend presentation rules for Device Knowledge status states.
 */

import assert from "node:assert/strict";
import test from "node:test";

import {
  deviceKnowledgeStatusPresentation,
  productDeviceKnowledgeStatusPresentation,
} from "./deviceKnowledgePresentation.js";

test("device knowledge scheduled and running statuses poll as indexing", () => {
  const scheduled = deviceKnowledgeStatusPresentation(deviceKnowledge("scheduled"));
  const running = deviceKnowledgeStatusPresentation(deviceKnowledge("running"));

  assert.equal(scheduled.label, "Indexing");
  assert.equal(scheduled.shouldPoll, true);
  assert.equal(running.label, "Indexing");
  assert.equal(running.shouldPoll, true);
});

test("device knowledge ready status is terminal", () => {
  const presentation = deviceKnowledgeStatusPresentation(
    deviceKnowledge("ready", {
      sourcesAnalyzed: 2,
      sourcesConsidered: 3,
      sourcesSkipped: 1,
    }),
  );

  assert.equal(presentation.label, "Ready");
  assert.equal(presentation.shouldPoll, false);
  assert.equal(presentation.detail.includes("analyzed 2"), true);
  assert.equal(presentation.detail.includes("reused 1"), true);
});

test("device knowledge degraded status describes partial local AI coverage", () => {
  const presentation = deviceKnowledgeStatusPresentation(
    deviceKnowledge(
      "degraded",
      {},
      "Local AI provider is unavailable; base Device Knowledge remains usable.",
    ),
  );

  assert.equal(presentation.label, "Partial");
  assert.equal(presentation.shouldPoll, false);
  assert.equal(presentation.description.includes("base Device Knowledge remains usable"), true);
});

test("device knowledge failed status does not imply base analysis failed", () => {
  const presentation = deviceKnowledgeStatusPresentation(deviceKnowledge("failed"));

  assert.equal(presentation.label, "Failed");
  assert.equal(presentation.shouldPoll, false);
  assert.equal(presentation.description.includes("base Device Knowledge remains usable"), true);
});

test("device knowledge cancelled status is terminal partial state", () => {
  const presentation = deviceKnowledgeStatusPresentation(
    deviceKnowledge("cancelled", {
      cancelled: true,
      sourcesAnalyzed: 4,
      sourcesConsidered: 8,
      sourcesSkipped: 2,
    }),
  );

  assert.equal(presentation.label, "Stopped");
  assert.equal(presentation.shouldPoll, false);
  assert.equal(presentation.detail.includes("6 / 8"), true);
});

test("product status shows device scan phase without blocking search", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceAnalysisPhase: {
        phase: "scanningApplications",
        reason: "Checking installed applications.",
        updatedAt: "123",
      },
    }),
  });

  assert.equal(presentation.state, "scanningApplications");
  assert.equal(presentation.isBusy, true);
  assert.equal(presentation.shouldPoll, true);
  assert.equal(presentation.detail.includes("keyword-supported"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status shows collection phase when base knowledge is being refreshed", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceAnalysisPhase: {
        phase: "collectingKnowledge",
        reason: "Collecting metadata and local documentation.",
        updatedAt: "123",
      },
    }),
  });

  assert.equal(presentation.state, "collectingKnowledge");
  assert.equal(presentation.isBusy, true);
  assert.equal(presentation.shouldPoll, true);
  assert.equal(presentation.message.includes("metadata"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status treats background documentation analysis as usable indexing", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceKnowledge: deviceKnowledge("running", {
        sourcesAnalyzed: 10,
        sourcesConsidered: 34,
        sourcesFailed: 1,
        sourcesSkipped: 1,
      }),
    }),
  });

  assert.equal(presentation.state, "analyzingDocumentation");
  assert.equal(presentation.isBusy, true);
  assert.equal(presentation.shouldPoll, true);
  assert.equal(presentation.showStopAnalysis, true);
  assert.equal(presentation.showContinueAnalysis, false);
  assert.equal(presentation.detail.includes("12 / 34"), true);
  assert.equal(presentation.message.includes("background"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status treats manual documentation analysis as usable background work", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    activityStatus: "analyzing",
    diagnostics: scanDiagnostics(),
  });

  assert.equal(presentation.state, "analyzingDocumentation");
  assert.equal(presentation.isBusy, true);
  assert.equal(presentation.showStopAnalysis, true);
  assert.equal(presentation.message.includes("background"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status shows stopped documentation analysis as partial with continue action", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceKnowledge: deviceKnowledge(
        "cancelled",
        {
          cancelled: true,
          sourcesAnalyzed: 10,
          sourcesConsidered: 34,
          sourcesFailed: 1,
          sourcesSkipped: 1,
        },
        "Analysis was stopped; completed Device Knowledge remains usable.",
      ),
    }),
  });

  assert.equal(presentation.state, "partial");
  assert.equal(presentation.isBusy, false);
  assert.equal(presentation.showStopAnalysis, false);
  assert.equal(presentation.showContinueAnalysis, true);
  assert.equal(presentation.message, "Analysis was stopped.");
  assert.equal(presentation.detail.includes("12 / 34"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status makes local AI unavailable a partial non-error state with setup action", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceKnowledge: deviceKnowledge(
        "degraded",
        {},
        "Local AI provider is unavailable; base Device Knowledge remains usable.",
      ),
    }),
  });

  assert.equal(presentation.state, "localAiUnavailable");
  assert.equal(presentation.tone, "localAiUnavailable");
  assert.equal(presentation.isBusy, false);
  assert.equal(presentation.showLocalAiSetup, true);
  assert.equal(presentation.message.includes("coverage is limited"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status keeps non-provider degraded knowledge as partial", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceKnowledge: deviceKnowledge("degraded", {}, "Some documentation sources remain queued."),
    }),
  });

  assert.equal(presentation.state, "partial");
  assert.equal(presentation.showLocalAiSetup, false);
  assert.equal(presentation.message.includes("incomplete"), true);
  assertNoRawRuntimeState(presentation);
});

test("product status reports ready Device Knowledge compactly", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      deviceKnowledge: deviceKnowledge("ready"),
    }),
  });

  assert.equal(presentation.state, "ready");
  assert.equal(presentation.shouldPoll, false);
  assert.equal(presentation.message, "Local app knowledge is up to date.");
});

test("product status keeps refresh failures separate from Local AI unavailable", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    diagnostics: scanDiagnostics({
      refreshError: "backend stack detail",
    }),
  });

  assert.equal(presentation.state, "error");
  assert.equal(presentation.showLocalAiSetup, false);
  assert.equal(presentation.message.includes("Previously indexed"), true);
  assert.equal(
    Object.values(presentation)
      .filter((value) => typeof value === "string")
      .join(" ")
      .includes("backend stack detail"),
    false,
  );
});

test("product status treats frontend command failures as update errors", () => {
  const presentation = productDeviceKnowledgeStatusPresentation({
    activityStatus: "failed",
    diagnostics: scanDiagnostics({
      deviceAnalysisPhase: {
        phase: "collectingKnowledge",
        reason: "stale active phase",
        updatedAt: "123",
      },
    }),
    errorMessage: "IPC unavailable",
  });

  assert.equal(presentation.state, "error");
  assert.equal(presentation.message.includes("Previously indexed"), true);
});

function deviceKnowledge(enrichmentStatus, summaryOverrides = {}, reason = null) {
  return {
    completeness:
      enrichmentStatus === "ready"
        ? "ready"
        : enrichmentStatus === "scheduled" || enrichmentStatus === "running"
          ? "indexing"
          : "partial",
    enrichmentStatus,
    lastSummary:
      Object.keys(summaryOverrides).length > 0
        ? {
            analysisBatches: 0,
            capabilitiesCreated: 0,
            capabilitiesReused: 0,
            cancelled: false,
            documentChunkEmbeddingsReused: 0,
            documentChunksAnalyzed: 0,
            documentChunksEmbedded: 0,
            documentChunksIndexed: 0,
            documentChunksRemoved: 0,
            documentChunksReused: 0,
            embeddingModel: "qwen3-embedding:0.6b",
            embeddingsWritten: 0,
            errors: [],
            evidenceRecords: 1,
            extractionModel: "qwen3:1.7b",
            maxBatchSources: 0,
            proposals: 1,
            sourcesAnalyzed: 0,
            sourcesConsidered: 0,
            sourcesFailed: 0,
            sourcesSkipped: 0,
            sourcesWithoutReadableText: 0,
            ...summaryOverrides,
          }
        : null,
    lastUpdatedAt: "123",
    reason,
  };
}

function scanDiagnostics(overrides = {}) {
  return {
    applications: [],
    applicationsWithCapabilitiesCount: 0,
    capabilityAnalysis: {
      errors: [],
      failed: 0,
      latestAnalyzedAt: null,
      latestEmbeddingModel: null,
      latestExtractionModel: null,
      skipped: 0,
      sourcesTracked: 0,
      succeeded: 0,
    },
    capabilityCatalog: {
      discovered: 0,
      seeded: 0,
      total: 0,
    },
    detectedApplicationCount: 0,
    deviceAnalysisPhase: {
      phase: "idle",
      reason: null,
      updatedAt: null,
    },
    deviceKnowledge: deviceKnowledge("ready"),
    embeddingIndex: {
      embeddedCapabilities: 0,
      embeddingModel: "qwen3-embedding:0.6b",
      missingCapabilities: 0,
    },
    inventoryReconciliation: null,
    lastScanAt: null,
    refreshError: null,
    scanCache: {
      currentScannerVersion: 1,
      lastSuccessfulScanAt: null,
      platform: "macos",
      reason: null,
      refreshIntervalSeconds: 86400,
      scannerVersion: null,
      status: "fresh",
    },
    scanWarnings: null,
    systemToolCount: 0,
    systemTools: [],
    ...overrides,
  };
}

function assertNoRawRuntimeState(presentation) {
  const visibleText = [presentation.title, presentation.message, presentation.detail ?? ""].join(
    " ",
  );

  for (const rawState of [
    "scheduled",
    "running",
    "degraded",
    "failed",
    "cancelled",
    "scanningApplications",
    "collectingKnowledge",
  ]) {
    assert.equal(visibleText.includes(rawState), false, rawState);
  }
}
