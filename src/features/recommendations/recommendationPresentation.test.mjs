import assert from "node:assert/strict";
import test from "node:test";

import {
  actionAvailability,
  availabilityBadges,
  capabilityLabel,
  formatMatchStrength,
  shouldSubmitQuery,
  splitRecommendations,
  visibleExplanationReasons,
} from "./recommendationPresentation.js";

test("empty primary query does not submit", () => {
  assert.equal(shouldSubmitQuery("   "), false);
  assert.equal(shouldSubmitQuery("record my screen"), true);
});

test("capability labels are user-readable in English and Ukrainian", () => {
  assert.equal(capabilityLabel("screen.record", "en"), "Screen recording");
  assert.equal(capabilityLabel("screen.record", "uk"), "Запис екрана");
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
