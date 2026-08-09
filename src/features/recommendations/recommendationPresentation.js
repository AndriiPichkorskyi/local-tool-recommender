// @ts-check

/** @typedef {import("../../types/ipc").ExplainedRecommendation} ExplainedRecommendation */
/** @typedef {import("../../types/ipc").QueryLanguage} QueryLanguage */

/** @type {Record<string, string>} */
const ENGLISH_CAPABILITY_LABELS = {
  "screen.capture": "Screenshot capture",
  "screen.record": "Screen recording",
  "image.ocr": "Image text extraction",
  "image.resize": "Image resizing",
  "image.convert": "Image conversion",
  "video.compress": "Video compression",
  "video.convert": "Video conversion",
  "pdf.merge": "PDF merging",
  "pdf.split": "PDF splitting",
  "files.batch_rename": "Batch file renaming",
  "files.archive": "Archive creation",
  "system.info": "System information",
};

/** @type {Record<string, string>} */
const UKRAINIAN_CAPABILITY_LABELS = {
  "screen.capture": "Створення скріншотів",
  "screen.record": "Запис екрана",
  "image.ocr": "Розпізнавання тексту на зображенні",
  "image.resize": "Зміна розміру зображення",
  "image.convert": "Перетворення зображення",
  "video.compress": "Стиснення відео",
  "video.convert": "Перетворення відео",
  "pdf.merge": "Об'єднання PDF",
  "pdf.split": "Розділення PDF",
  "files.batch_rename": "Пакетне перейменування файлів",
  "files.archive": "Створення архіву",
  "system.info": "Інформація про систему",
};

/**
 * @param {string | null | undefined} capabilityId
 * @param {QueryLanguage} language
 */
export function capabilityLabel(capabilityId, language) {
  if (!capabilityId) {
    return language === "uk" ? "Невідома задача" : "Unknown task";
  }

  const labels = language === "uk" ? UKRAINIAN_CAPABILITY_LABELS : ENGLISH_CAPABILITY_LABELS;

  return labels[capabilityId] ?? capabilityId;
}

/**
 * @param {number} confidence
 * @param {QueryLanguage} [language]
 */
export function formatMatchStrength(confidence, language = "en") {
  const boundedConfidence = Math.max(0, Math.min(1, confidence));
  const score = Math.round(boundedConfidence * 100);

  if (language === "uk") {
    const label = score >= 85 ? "Сильний збіг" : score >= 65 ? "Добрий збіг" : "Можливий збіг";

    return `${label} (${score}/100)`;
  }

  const label = score >= 85 ? "Strong match" : score >= 65 ? "Good match" : "Possible match";

  return `${label} (${score}/100)`;
}

/**
 * @param {ExplainedRecommendation[]} recommendations
 */
export function splitRecommendations(recommendations) {
  return {
    primary: recommendations[0] ?? null,
    alternatives: recommendations.slice(1, 3),
  };
}

/**
 * @param {ExplainedRecommendation} recommendation
 * @param {number} [limit]
 */
export function visibleExplanationReasons(recommendation, limit = 4) {
  return recommendation.explanation.reasons.slice(0, limit);
}

/**
 * @param {ExplainedRecommendation} recommendation
 */
export function availabilityBadges(recommendation) {
  const badges = ["Available on this device"];
  const catalogApplication = recommendation.candidate.catalogApplication;

  if (recommendation.candidate.systemTool) {
    badges.push("Built-in system application");
  }

  if (catalogApplication?.isFree) {
    badges.push("Catalog: free");
  }

  if (catalogApplication?.isLocal) {
    badges.push("Catalog: local app");
  }

  return badges;
}

/**
 * @param {ExplainedRecommendation} recommendation
 */
export function actionAvailability(recommendation) {
  if (recommendation.candidate.launchAvailability.status === "unknown") {
    return {
      disabled: true,
      label: "Open unavailable",
      reason: "Opening from this screen is not available yet.",
    };
  }

  return {
    disabled: true,
    label: "Open unavailable",
    reason: "No validated action is available for this recommendation.",
  };
}

/**
 * @param {string} query
 */
export function shouldSubmitQuery(query) {
  return query.trim().length > 0;
}
