/**
 * File overview: Tests frontend recommendation presentation helpers and non-success states.
 */

import assert from "node:assert/strict";
import test from "node:test";

import {
  actionAvailability,
  capabilityDisplayName,
  availabilityBadges,
  capabilityLabel,
  errorStatePresentation,
  formatMatchStrength,
  idleStatePresentation,
  loadingStateForQuery,
  loadingStatePresentation,
  noCandidatesPresentation,
  semanticUnavailablePresentation,
  shouldSubmitQuery,
  shouldRenderRecommendationUi,
  splitRecommendations,
  unknownIntentPresentation,
  visibleExplanationReasons,
} from "./recommendationPresentation.js";

test("empty primary query does not submit", () => {
  assert.equal(shouldSubmitQuery("   "), false);
  assert.equal(shouldSubmitQuery("record my screen"), true);
});

test("capability labels are user-readable in English and Ukrainian", () => {
  assert.equal(capabilityLabel("screen.record", "en"), "Screen recording");
  assert.equal(capabilityLabel("screen.record", "uk"), "Запис екрана");
  assert.equal(
    capabilityDisplayName(capability("discovered.database_backup", "Database backup"), null, "en"),
    "Database backup",
  );
});

test("match strength is not presented as probability", () => {
  const label = formatMatchStrength(0.84);

  assert.equal(label, "Good match (84/100)");
  assert.equal(formatMatchStrength(0.88, "uk"), "Сильний збіг (88/100)");
  assert.equal(label.includes("%"), false);
  assert.equal(label.toLowerCase().includes("probability"), false);
});

test("primary and alternative recommendations preserve backend ranking order", () => {
  const ranked = [
    recommendation("first", "First", "screen.record"),
    recommendation("second", "Second", "screen.record"),
    recommendation("third", "Third", "screen.record"),
    recommendation("fourth", "Fourth", "screen.record"),
  ];

  const { primary, alternatives } = splitRecommendations(ranked);

  assert.equal(primary?.candidate.detectedApplication.name, "First");
  assert.deepEqual(
    alternatives.map((item) => item.candidate.detectedApplication.name),
    ["Second", "Third"],
  );
});

test("explanation rendering uses backend-provided reasons", () => {
  const item = recommendation("preview", "Preview", "pdf.merge", [
    "Confirmed support for merging PDF files",
    "Confirmed by the application capability catalog",
    "Built-in system application",
    "Marked as free in the application catalog",
    "Listed as a local application in the catalog",
  ]);

  assert.deepEqual(
    visibleExplanationReasons(item).map((reason) => reason.text),
    [
      "Confirmed support for merging PDF files",
      "Confirmed by the application capability catalog",
      "Built-in system application",
      "Marked as free in the application catalog",
    ],
  );
});

test("availability badges come from candidate and catalog state", () => {
  const badges = availabilityBadges(recommendation("screenshot", "Screenshot", "screen.capture"));

  assert.deepEqual(badges, [
    "Available on this device",
    "Built-in system application",
    "Catalog: free",
    "Catalog: local app",
  ]);
  assert.equal(
    badges.some((badge) => badge.toLowerCase().includes("offline")),
    false,
  );
});

test("unsupported launch action is not presented as functional", () => {
  const action = actionAvailability(recommendation("archive", "Archive Utility", "files.archive"));

  assert.equal(action.disabled, true);
  assert.equal(action.label, "Open unavailable");
});

test("idle and loading states have distinct presentation and loading clears stale result", () => {
  const idle = idleStatePresentation();
  const loading = loadingStateForQuery("  merge pdfs  ");
  const loadingCopy = loadingStatePresentation(loading.query);

  assert.equal(idle.title, "Describe what you want to do");
  assert.deepEqual(loading, { query: "merge pdfs", status: "loading" });
  assert.equal("result" in loading, false);
  assert.equal(loadingCopy.title, "Finding recommendations");
  assert.equal(loadingCopy.description.includes("merge pdfs"), true);
});

test("recommendation state is the only state that renders recommendation UI", () => {
  const recommended = pipelineResult("recommendations", "screen.capture", [
    recommendation("screenshot", "Screenshot", "screen.capture"),
  ]);
  const unknown = pipelineResult("unknownIntent", null, []);
  const noCandidates = pipelineResult("noCandidates", "image.ocr", []);
  const semanticUnavailable = pipelineResult("semanticUnavailable", null, []);

  assert.equal(shouldRenderRecommendationUi(recommended), true);
  assert.equal(shouldRenderRecommendationUi(unknown), false);
  assert.equal(shouldRenderRecommendationUi(noCandidates), false);
  assert.equal(shouldRenderRecommendationUi(semanticUnavailable), false);
});

test("unknown intent presentation does not imply a missing application", () => {
  const presentation = unknownIntentPresentation(pipelineResult("unknownIntent", null, []));

  assert.equal(presentation.title, "Supported local task not recognized");
  assert.equal(presentation.description.includes("supported local task"), true);
  assert.equal(presentation.description.includes("install"), false);
});

test("unknown intent presentation surfaces which stage rejected the query", () => {
  const belowMinScore = unknownIntentPresentation(
    pipelineResult("unknownIntent", null, [], null, "below_min_score"),
  );
  const gateRejected = unknownIntentPresentation(
    pipelineResult("unknownIntent", null, [], null, "gate_rejected"),
  );
  const noReason = unknownIntentPresentation(pipelineResult("unknownIntent", null, []));

  assert.equal(belowMinScore.meta.includes("threshold"), true);
  assert.equal(gateRejected.meta.includes("quality/shortlist"), true);
  assert.equal(noReason.meta, null);
});

test("no-candidates presentation preserves capability meaning", () => {
  const presentation = noCandidatesPresentation(
    pipelineResult("noCandidates", "image.ocr", [], capability("image.ocr", "Image OCR")),
  );

  assert.equal(presentation.eyebrow, "Intent detected");
  assert.equal(presentation.title, "Image text extraction");
  assert.equal(presentation.description.includes("No detected local tool"), true);
  assert.equal(presentation.meta.includes("image.ocr"), true);
});

test("dynamic no-candidates presentation uses backend capability context", () => {
  const presentation = noCandidatesPresentation(
    pipelineResult(
      "noCandidates",
      "discovered.database_backup",
      [],
      capability("discovered.database_backup", "Database backup"),
    ),
  );

  assert.equal(presentation.title, "Database backup");
  assert.equal(presentation.capabilityDescription, "Create a backup of a PostgreSQL database.");
});

test("semantic-unavailable and unexpected-error states are separate", () => {
  const semantic = semanticUnavailablePresentation(pipelineResult("semanticUnavailable", null, []));
  const error = errorStatePresentation("Database failed");

  assert.equal(semantic.title, "Semantic matching unavailable");
  assert.equal(semantic.description.includes("Keyword-supported tasks still work"), true);
  assert.equal(error.title, "Recommendation search failed");
  assert.equal(error.description, "Database failed");
});

/**
 * @param {string} id
 * @param {string} name
 * @param {string} capabilityId
 * @param {string[]} [reasonTexts]
 */
function recommendation(id, name, capabilityId, reasonTexts = ["Backend reason"]) {
  return {
    candidate: {
      capabilityId,
      catalogApplication: {
        id,
        identifier: `com.example.${id}`,
        isFree: true,
        isLocal: true,
        isSystem: true,
        name,
        platform: "macos",
      },
      detectedApplication: {
        applicationId: id,
        detectedAt: "2026-08-09 12:00:00",
        id,
        identifier: `com.example.${id}`,
        matchMethod: "identifier",
        name,
        path: `/Applications/${name}.app`,
        platform: "macos",
        version: "1.0",
      },
      evidence: [],
      launchAvailability: {
        reason: "launch_target_not_persisted",
        status: "unknown",
      },
      strongestEvidence: {
        capabilityId,
        collectedAt: "2026-08-09 12:00:00",
        confidence: 0.95,
        detectedApplicationId: id,
        evidenceText: "Fixture evidence",
        id: `${id}-evidence`,
        inferenceMethod: "curated",
        sourceReference: `application_capabilities:${id}`,
        sourceType: "curated_catalog",
      },
      systemTool: true,
    },
    explanation: {
      language: "en",
      reasons: reasonTexts.map((text, index) => ({
        kind: index === 0 ? "capabilityEvidence" : "evidenceSource",
        source: "backend",
        text,
      })),
    },
    factors: [],
    rankingScore: 91.5,
  };
}

function pipelineResult(
  status,
  capabilityId,
  recommendations,
  capabilityRecord = null,
  rejectionReason = null,
) {
  return {
    candidateCount: recommendations.length,
    capability: capabilityRecord,
    intent: {
      alternatives: [],
      capabilityId,
      confidence: capabilityId ? 0.86 : 0,
      matches: [],
      method: status === "semanticUnavailable" ? "keywordFallback" : "semantic",
      status: capabilityId ? "matched" : "unknown",
    },
    language: "en",
    normalizedQuery: "fixture query",
    originalQuery: "fixture query",
    recommendations,
    rejectionReason,
    status,
    tokens: ["fixture", "query"],
  };
}

function capability(id, name) {
  return {
    description:
      id === "discovered.database_backup"
        ? "Create a backup of a PostgreSQL database."
        : `${name} capability.`,
    id,
    name,
  };
}
