// @ts-check

/**
 * File overview: Maps backend recommendation data into display labels, badges, and text.
 */

/** @typedef {import("../../types/ipc").CapabilityRecord} CapabilityRecord */
/** @typedef {import("../../types/ipc").ExplainedRecommendation} ExplainedRecommendation */
/** @typedef {import("../../types/ipc").RecommendationPipelineResult} RecommendationPipelineResult */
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
 * @param {CapabilityRecord | null | undefined} capability
 * @param {string | null | undefined} capabilityId
 * @param {QueryLanguage} language
 */
export function capabilityDisplayName(capability, capabilityId, language) {
  const id = capabilityId ?? capability?.id ?? null;
  const label = capabilityLabel(id, language);

  if (id && label !== id) {
    return label;
  }

  return capability?.name ?? label;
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

export function idleStatePresentation() {
  return {
    description:
      "Use the primary input above for natural-language tasks. Device Analysis below is only for inspecting detected applications.",
    title: "Describe what you want to do",
  };
}

/**
 * @param {string} query
 * @returns {{ query: string; status: "loading" }}
 */
export function loadingStateForQuery(query) {
  return {
    query: query.trim(),
    status: "loading",
  };
}

/**
 * @param {string} query
 */
export function loadingStatePresentation(query) {
  return {
    description: `Checking "${query}" against detected local tools.`,
    title: "Finding recommendations",
  };
}

/**
 * @param {string} message
 */
export function errorStatePresentation(message) {
  return {
    description: message || "Could not run the recommendation pipeline.",
    title: "Recommendation search failed",
  };
}

/** @type {Record<string, { en: string; uk: string }>} */
const REJECTION_REASON_LABELS = {
  gate_rejected: {
    en: "Rejected: a candidate scored high enough but was discarded by a quality/shortlist check",
    uk: "Відхилено: кандидат мав достатню оцінку, але не пройшов перевірку якості/шортліста",
  },
  below_min_score: {
    en: "Rejected: no candidate reached the semantic match threshold",
    uk: "Відхилено: жоден кандидат не досяг порогу семантичного збігу",
  },
  no_candidates: {
    en: "Rejected: no locally available tool has confirmed evidence for this capability",
    uk: "Відхилено: жоден локальний інструмент не має підтверджених доказів для цієї можливості",
  },
  semantic_unavailable: {
    en: "Rejected: semantic matching infrastructure is unavailable",
    uk: "Відхилено: інфраструктура семантичного пошуку недоступна",
  },
  documents_found: {
    en: "No matching capability, but related application documentation was found",
    uk: "Відповідної можливості не знайдено, але знайдено пов'язану документацію застосунків",
  },
};

/**
 * @param {string | null | undefined} rejectionReason
 * @param {QueryLanguage} language
 */
export function rejectionReasonMeta(rejectionReason, language) {
  if (!rejectionReason) {
    return null;
  }

  const label = REJECTION_REASON_LABELS[rejectionReason];
  const isUkrainian = language === "uk";

  if (!label) {
    return `${isUkrainian ? "Причина відмови" : "Rejection reason"}: ${rejectionReason}`;
  }

  return isUkrainian ? label.uk : label.en;
}

/**
 * @param {RecommendationPipelineResult} result
 */
export function unknownIntentPresentation(result) {
  const isUkrainian = result.language === "uk";

  return {
    description: isUkrainian
      ? `Спробуйте описати підтримувану локальну задачу конкретніше. Запит: "${result.originalQuery}".`
      : `Try describing a supported local task more specifically. Query: "${result.originalQuery}".`,
    meta: rejectionReasonMeta(result.rejectionReason, result.language),
    title: isUkrainian
      ? "Не вдалося визначити підтримувану локальну задачу"
      : "Supported local task not recognized",
  };
}

/**
 * @param {RecommendationPipelineResult} result
 */
export function noCandidatesPresentation(result) {
  const isUkrainian = result.language === "uk";
  const capabilityId = result.intent.capabilityId ?? result.capability?.id ?? null;
  const capabilityName = capabilityDisplayName(result.capability, capabilityId, result.language);

  return {
    capabilityDescription: result.capability?.description ?? null,
    description: isUkrainian
      ? "На цьому пристрої не знайдено локального інструмента з підтвердженими доказами для цієї можливості."
      : "No detected local tool has confirmed evidence for this capability on this device.",
    eyebrow: isUkrainian ? "Задачу визначено" : "Intent detected",
    meta: `${isUkrainian ? "Сила збігу" : "Match strength"}: ${formatMatchStrength(
      result.intent.confidence,
      result.language,
    )}${capabilityId ? ` · ${capabilityId}` : ""}`,
    title: capabilityName,
  };
}

/**
 * @param {RecommendationPipelineResult} result
 */
export function semanticUnavailablePresentation(result) {
  const isUkrainian = result.language === "uk";

  return {
    description: isUkrainian
      ? `Базові задачі з ключовими словами усе ще працюють. Семантичний пошук зараз недоступний; запустіть або налаштуйте Local AI нижче, щоб перевірити ширші запити. Запит: "${result.originalQuery}".`
      : `Keyword-supported tasks still work. Semantic matching is unavailable right now; start or set up Local AI below to check broader requests. Query: "${result.originalQuery}".`,
    meta: rejectionReasonMeta(result.rejectionReason, result.language),
    title: isUkrainian ? "Семантичний пошук недоступний" : "Semantic matching unavailable",
  };
}

/**
 * @param {RecommendationPipelineResult} result
 */
export function shouldRenderRecommendationUi(result) {
  return result.status === "recommendations" && result.recommendations.length > 0;
}
