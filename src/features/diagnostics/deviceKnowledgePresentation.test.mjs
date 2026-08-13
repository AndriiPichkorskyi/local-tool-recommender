import assert from "node:assert/strict";
import test from "node:test";

import { deviceKnowledgeStatusPresentation } from "./deviceKnowledgePresentation.js";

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
            capabilitiesCreated: 0,
            capabilitiesReused: 0,
            embeddingModel: "qwen3-embedding:0.6b",
            embeddingsWritten: 0,
            errors: [],
            evidenceRecords: 1,
            extractionModel: "qwen3:1.7b",
            proposals: 1,
            sourcesAnalyzed: 0,
            sourcesConsidered: 0,
            sourcesFailed: 0,
            sourcesSkipped: 0,
            ...summaryOverrides,
          }
        : null,
    lastUpdatedAt: "123",
    reason,
  };
}
