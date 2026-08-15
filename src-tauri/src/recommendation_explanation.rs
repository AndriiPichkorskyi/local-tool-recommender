// File overview: Builds user-facing explanation reasons from persisted evidence and ranking factors.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::candidate_resolution::RecommendationCandidate;
use crate::query_normalization::QueryLanguage;
use crate::recommendation_ranking::{RankedRecommendation, RankingFactor, RankingFactorKind};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainedRecommendation {
    pub candidate: RecommendationCandidate,
    pub ranking_score: f64,
    pub factors: Vec<RankingFactor>,
    pub explanation: RecommendationExplanation,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationExplanation {
    pub language: QueryLanguage,
    pub reasons: Vec<ExplanationReason>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplanationReason {
    pub kind: ExplanationReasonKind,
    pub text: String,
    pub source: String,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExplanationReasonKind {
    CapabilityEvidence,
    EvidenceSource,
    CorroboratingEvidence,
    SystemTool,
    FreeStatus,
    LocalStatus,
}

pub(crate) fn explain_ranked_recommendations(
    recommendations: Vec<RankedRecommendation>,
    query_language: QueryLanguage,
) -> Vec<ExplainedRecommendation> {
    recommendations
        .into_iter()
        .map(|recommendation| explain_ranked_recommendation(recommendation, query_language))
        .collect()
}

fn explain_ranked_recommendation(
    recommendation: RankedRecommendation,
    query_language: QueryLanguage,
) -> ExplainedRecommendation {
    let explanation = recommendation_explanation(&recommendation, query_language);

    ExplainedRecommendation {
        candidate: recommendation.candidate,
        ranking_score: recommendation.ranking_score,
        factors: recommendation.factors,
        explanation,
    }
}

fn recommendation_explanation(
    recommendation: &RankedRecommendation,
    query_language: QueryLanguage,
) -> RecommendationExplanation {
    let language = explanation_language(query_language);
    let mut reasons = Vec::new();
    let mut seen_kinds = BTreeSet::new();

    push_capability_evidence_reason(recommendation, language, &mut reasons, &mut seen_kinds);
    push_evidence_source_reason(recommendation, language, &mut reasons, &mut seen_kinds);
    push_positive_factor_reason(
        recommendation,
        RankingFactorKind::CorroboratingEvidence,
        ExplanationReasonKind::CorroboratingEvidence,
        text(language, ReasonText::CorroboratingEvidence),
        &mut reasons,
        &mut seen_kinds,
    );
    push_positive_factor_reason(
        recommendation,
        RankingFactorKind::SystemTool,
        ExplanationReasonKind::SystemTool,
        text(language, ReasonText::SystemTool),
        &mut reasons,
        &mut seen_kinds,
    );
    push_positive_factor_reason(
        recommendation,
        RankingFactorKind::FreeStatus,
        ExplanationReasonKind::FreeStatus,
        text(language, ReasonText::FreeStatus),
        &mut reasons,
        &mut seen_kinds,
    );
    push_positive_factor_reason(
        recommendation,
        RankingFactorKind::LocalStatus,
        ExplanationReasonKind::LocalStatus,
        text(language, ReasonText::LocalStatus),
        &mut reasons,
        &mut seen_kinds,
    );

    RecommendationExplanation { language, reasons }
}

fn explanation_language(query_language: QueryLanguage) -> QueryLanguage {
    match query_language {
        QueryLanguage::Ukrainian => QueryLanguage::Ukrainian,
        QueryLanguage::English | QueryLanguage::Unknown => QueryLanguage::English,
    }
}

fn push_capability_evidence_reason(
    recommendation: &RankedRecommendation,
    language: QueryLanguage,
    reasons: &mut Vec<ExplanationReason>,
    seen_kinds: &mut BTreeSet<ExplanationReasonKind>,
) {
    let label = capability_label(&recommendation.candidate.capability_id, language);
    let reason = match language {
        QueryLanguage::Ukrainian => format!("Підтверджено підтримку {label}"),
        QueryLanguage::English | QueryLanguage::Unknown => format!("Confirmed support for {label}"),
    };

    push_reason(
        reasons,
        seen_kinds,
        ExplanationReasonKind::CapabilityEvidence,
        reason,
        "candidate.strongest_evidence.capability_id",
    );
}

fn push_evidence_source_reason(
    recommendation: &RankedRecommendation,
    language: QueryLanguage,
    reasons: &mut Vec<ExplanationReason>,
    seen_kinds: &mut BTreeSet<ExplanationReasonKind>,
) {
    let Some(method_factor) =
        positive_factor(recommendation, RankingFactorKind::EvidenceMethodQuality)
    else {
        return;
    };

    let Some(reason_text) = evidence_source_text(
        &recommendation.candidate.strongest_evidence.inference_method,
        language,
    ) else {
        return;
    };

    push_reason(
        reasons,
        seen_kinds,
        ExplanationReasonKind::EvidenceSource,
        reason_text,
        &method_factor.source,
    );
}

fn push_positive_factor_reason(
    recommendation: &RankedRecommendation,
    factor_kind: RankingFactorKind,
    reason_kind: ExplanationReasonKind,
    reason_text: &str,
    reasons: &mut Vec<ExplanationReason>,
    seen_kinds: &mut BTreeSet<ExplanationReasonKind>,
) {
    let Some(factor) = positive_factor(recommendation, factor_kind) else {
        return;
    };

    push_reason(
        reasons,
        seen_kinds,
        reason_kind,
        reason_text,
        &factor.source,
    );
}

fn push_reason(
    reasons: &mut Vec<ExplanationReason>,
    seen_kinds: &mut BTreeSet<ExplanationReasonKind>,
    kind: ExplanationReasonKind,
    text: impl Into<String>,
    source: &str,
) {
    if !seen_kinds.insert(kind) {
        return;
    }

    reasons.push(ExplanationReason {
        kind,
        text: text.into(),
        source: source.to_string(),
    });
}

fn positive_factor(
    recommendation: &RankedRecommendation,
    kind: RankingFactorKind,
) -> Option<&RankingFactor> {
    recommendation
        .factors
        .iter()
        .find(|factor| factor.kind == kind && factor.contribution > 0.0)
}

#[derive(Clone, Copy)]
enum ReasonText {
    CorroboratingEvidence,
    SystemTool,
    FreeStatus,
    LocalStatus,
}

fn text(language: QueryLanguage, text: ReasonText) -> &'static str {
    match (language, text) {
        (QueryLanguage::Ukrainian, ReasonText::CorroboratingEvidence) => {
            "Підтримку можливості підтверджено кількома незалежними джерелами"
        }
        (QueryLanguage::Ukrainian, ReasonText::SystemTool) => "Вбудована системна програма",
        (QueryLanguage::Ukrainian, ReasonText::FreeStatus) => {
            "Позначено як безкоштовний інструмент у каталозі"
        }
        (QueryLanguage::Ukrainian, ReasonText::LocalStatus) => {
            "У каталозі позначено як локальну програму"
        }
        (_, ReasonText::CorroboratingEvidence) => {
            "Capability support is confirmed by multiple evidence sources"
        }
        (_, ReasonText::SystemTool) => "Built-in system application",
        (_, ReasonText::FreeStatus) => "Marked as free in the application catalog",
        (_, ReasonText::LocalStatus) => "Listed as a local application in the catalog",
    }
}

fn evidence_source_text(inference_method: &str, language: QueryLanguage) -> Option<String> {
    match (language, inference_method) {
        (QueryLanguage::Ukrainian, "curated") => {
            Some("Підтверджено каталогом можливостей програми".to_string())
        }
        (QueryLanguage::Ukrainian, "documentation_rule") => {
            Some("Підтверджено знайденою документацією програми".to_string())
        }
        (QueryLanguage::Ukrainian, "metadata_rule") => {
            Some("Підтверджено метаданими програми".to_string())
        }
        (_, "curated") => Some("Confirmed by the application capability catalog".to_string()),
        (_, "documentation_rule") => {
            Some("Supported by discovered application documentation".to_string())
        }
        (_, "metadata_rule") => Some("Supported by application metadata".to_string()),
        _ => None,
    }
}

fn capability_label(capability_id: &str, language: QueryLanguage) -> &'static str {
    match language {
        QueryLanguage::Ukrainian => ukrainian_capability_label(capability_id),
        QueryLanguage::English | QueryLanguage::Unknown => english_capability_label(capability_id),
    }
}

fn english_capability_label(capability_id: &str) -> &'static str {
    match capability_id {
        "screen.capture" => "taking screenshots",
        "screen.record" => "screen recording",
        "image.ocr" => "extracting text from images",
        "image.resize" => "resizing images",
        "image.convert" => "converting images",
        "video.compress" => "compressing video",
        "video.convert" => "converting video",
        "pdf.merge" => "merging PDF files",
        "pdf.split" => "splitting PDF files",
        "files.batch_rename" => "renaming files in batches",
        "files.archive" => "creating archives",
        "system.info" => "viewing system information",
        _ => "the requested capability",
    }
}

fn ukrainian_capability_label(capability_id: &str) -> &'static str {
    match capability_id {
        "screen.capture" => "створення скріншотів",
        "screen.record" => "запису екрана",
        "image.ocr" => "розпізнавання тексту на зображеннях",
        "image.resize" => "зміни розміру зображень",
        "image.convert" => "перетворення зображень",
        "video.compress" => "стиснення відео",
        "video.convert" => "перетворення відео",
        "pdf.merge" => "об'єднання PDF-файлів",
        "pdf.split" => "розділення PDF-файлів",
        "files.batch_rename" => "пакетного перейменування файлів",
        "files.archive" => "створення архівів",
        "system.info" => "перегляду інформації про систему",
        _ => "запитаної можливості",
    }
}

#[cfg(test)]
mod tests {
    use crate::candidate_resolution::{
        CandidateCatalogApplication, CandidateDetectedApplication, CandidateEvidence,
        CandidateLaunchAvailability, CandidateLaunchAvailabilityStatus, RecommendationCandidate,
    };
    use crate::recommendation_ranking::{rank_candidates, RankingFactorKind};

    use super::*;

    #[test]
    fn capability_evidence_reason_is_generated() {
        let explanation = explanation_for(candidate(
            "preview",
            "Preview",
            "pdf.merge",
            "curated",
            false,
            true,
            true,
        ));

        assert_reason(
            &explanation,
            ExplanationReasonKind::CapabilityEvidence,
            "Confirmed support for merging PDF files",
        );
    }

    #[test]
    fn system_factor_produces_system_reason() {
        let explanation = explanation_for(candidate(
            "screenshot",
            "Screenshot",
            "screen.capture",
            "curated",
            true,
            true,
            true,
        ));

        assert_reason(
            &explanation,
            ExplanationReasonKind::SystemTool,
            "Built-in system application",
        );
    }

    #[test]
    fn free_reason_is_present_only_for_positive_free_factor() {
        let free_explanation = explanation_for(candidate(
            "free-tool",
            "Free Tool",
            "image.resize",
            "curated",
            false,
            true,
            true,
        ));
        let paid_explanation = explanation_for(candidate(
            "paid-tool",
            "Paid Tool",
            "image.resize",
            "curated",
            false,
            false,
            true,
        ));

        assert_reason(
            &free_explanation,
            ExplanationReasonKind::FreeStatus,
            "Marked as free in the application catalog",
        );
        assert_no_reason(&paid_explanation, ExplanationReasonKind::FreeStatus);
    }

    #[test]
    fn local_reason_is_present_only_for_positive_local_factor() {
        let local_explanation = explanation_for(candidate(
            "local-tool",
            "Local Tool",
            "video.convert",
            "curated",
            false,
            true,
            true,
        ));
        let non_local_explanation = explanation_for(candidate(
            "non-local-tool",
            "Non Local Tool",
            "video.convert",
            "curated",
            false,
            true,
            false,
        ));

        assert_reason(
            &local_explanation,
            ExplanationReasonKind::LocalStatus,
            "Listed as a local application in the catalog",
        );
        assert_no_reason(&non_local_explanation, ExplanationReasonKind::LocalStatus);
    }

    #[test]
    fn corroborating_reason_is_present_only_when_ranking_applies_bonus() {
        let single_source_explanation = explanation_for(candidate(
            "single-source",
            "Single Source",
            "files.archive",
            "curated",
            false,
            true,
            true,
        ));
        let corroborated_explanation = explanation_for(candidate_with_independent_evidence(
            "corroborated",
            "Corroborated",
            "files.archive",
        ));

        assert_no_reason(
            &single_source_explanation,
            ExplanationReasonKind::CorroboratingEvidence,
        );
        assert_reason(
            &corroborated_explanation,
            ExplanationReasonKind::CorroboratingEvidence,
            "Capability support is confirmed by multiple evidence sources",
        );
    }

    #[test]
    fn unknown_and_deferred_factors_are_not_invented() {
        let explanation = explanation_for(candidate(
            "archive-tool",
            "Archive Tool",
            "files.archive",
            "curated",
            false,
            true,
            true,
        ));
        let joined_text = explanation_text(&explanation);

        assert!(!joined_text.contains("ease"));
        assert!(!joined_text.contains("format"));
        assert!(!joined_text.contains("launch"));
        assert!(!joined_text.contains("installed"));
    }

    #[test]
    fn local_reason_does_not_claim_offline_operation() {
        let explanation = explanation_for(candidate(
            "local-tool",
            "Local Tool",
            "system.info",
            "curated",
            false,
            true,
            true,
        ));
        let joined_text = explanation_text(&explanation);

        assert!(!joined_text.contains("offline"));
        assert!(!joined_text.contains("works locally"));
        assert!(!joined_text.contains("офлайн"));
    }

    #[test]
    fn explanation_does_not_claim_statistical_probability() {
        let explanation = explanation_for(candidate(
            "recorder",
            "Recorder",
            "screen.record",
            "curated",
            false,
            true,
            true,
        ));
        let joined_text = explanation_text(&explanation);

        assert!(!joined_text.contains("probability"));
        assert!(!joined_text.contains("chance"));
        assert!(!joined_text.contains('%'));
        assert!(!joined_text.contains("ймовір"));
    }

    #[test]
    fn ukrainian_explanation_output_uses_ukrainian_templates() {
        let explanation = explanation_for_language(
            candidate(
                "preview",
                "Preview",
                "pdf.merge",
                "curated",
                false,
                true,
                true,
            ),
            QueryLanguage::Ukrainian,
        );

        assert_eq!(explanation.language, QueryLanguage::Ukrainian);
        assert_reason(
            &explanation,
            ExplanationReasonKind::CapabilityEvidence,
            "Підтверджено підтримку об'єднання PDF-файлів",
        );
        assert_reason(
            &explanation,
            ExplanationReasonKind::EvidenceSource,
            "Підтверджено каталогом можливостей програми",
        );
    }

    #[test]
    fn english_explanation_output_uses_english_templates() {
        let explanation = explanation_for_language(
            candidate(
                "recorder",
                "Recorder",
                "screen.record",
                "documentation_rule",
                false,
                true,
                true,
            ),
            QueryLanguage::English,
        );

        assert_eq!(explanation.language, QueryLanguage::English);
        assert_reason(
            &explanation,
            ExplanationReasonKind::CapabilityEvidence,
            "Confirmed support for screen recording",
        );
        assert_reason(
            &explanation,
            ExplanationReasonKind::EvidenceSource,
            "Supported by discovered application documentation",
        );
    }

    #[test]
    fn unknown_query_language_defaults_to_english_output() {
        let explanation = explanation_for_language(
            candidate(
                "ocr-tool",
                "OCR Tool",
                "image.ocr",
                "metadata_rule",
                false,
                true,
                true,
            ),
            QueryLanguage::Unknown,
        );

        assert_eq!(explanation.language, QueryLanguage::English);
        assert_reason(
            &explanation,
            ExplanationReasonKind::CapabilityEvidence,
            "Confirmed support for extracting text from images",
        );
    }

    #[test]
    fn recommendation_with_only_capability_evidence_gets_useful_reason() {
        let explanation = explanation_for(unmatched_candidate(
            "unmatched-tool",
            "Unmatched Tool",
            "image.convert",
            "unknown_method",
        ));

        assert_eq!(explanation.reasons.len(), 1);
        assert_reason(
            &explanation,
            ExplanationReasonKind::CapabilityEvidence,
            "Confirmed support for converting images",
        );
    }

    #[test]
    fn reasons_are_ordered_deterministically() {
        let first = explanation_for(candidate_with_independent_evidence(
            "system-tool",
            "System Tool",
            "files.archive",
        ));
        let second = explanation_for(candidate_with_independent_evidence(
            "system-tool",
            "System Tool",
            "files.archive",
        ));
        let expected_order = vec![
            ExplanationReasonKind::CapabilityEvidence,
            ExplanationReasonKind::EvidenceSource,
            ExplanationReasonKind::CorroboratingEvidence,
            ExplanationReasonKind::SystemTool,
            ExplanationReasonKind::FreeStatus,
            ExplanationReasonKind::LocalStatus,
        ];

        assert_eq!(reason_kinds(&first), expected_order);
        assert_eq!(first, second);
    }

    #[test]
    fn duplicate_equivalent_reasons_are_not_produced() {
        let mut ranked = ranked_recommendation(candidate(
            "system-tool",
            "System Tool",
            "screen.capture",
            "curated",
            true,
            true,
            true,
        ));
        let duplicate_system_factor = ranked
            .factors
            .iter()
            .find(|factor| factor.kind == RankingFactorKind::SystemTool)
            .expect("fixture should include system factor")
            .clone();
        ranked.factors.push(duplicate_system_factor);

        let explanation = explain_ranked_recommendation(ranked, QueryLanguage::English).explanation;

        assert_eq!(
            explanation
                .reasons
                .iter()
                .filter(|reason| reason.kind == ExplanationReasonKind::SystemTool)
                .count(),
            1
        );
    }

    fn explanation_for(candidate: RecommendationCandidate) -> RecommendationExplanation {
        explanation_for_language(candidate, QueryLanguage::English)
    }

    fn explanation_for_language(
        candidate: RecommendationCandidate,
        language: QueryLanguage,
    ) -> RecommendationExplanation {
        explain_ranked_recommendation(ranked_recommendation(candidate), language).explanation
    }

    fn ranked_recommendation(candidate: RecommendationCandidate) -> RankedRecommendation {
        let capability_id = candidate.capability_id.clone();
        rank_candidates(&capability_id, vec![candidate])
            .pop()
            .expect("single candidate should rank")
    }

    fn candidate(
        id: &str,
        name: &str,
        capability_id: &str,
        inference_method: &str,
        system_tool: bool,
        is_free: bool,
        is_local: bool,
    ) -> RecommendationCandidate {
        let strongest_evidence = evidence(
            &format!("{id}-curated-evidence"),
            id,
            capability_id,
            "curated_catalog",
            &format!("application_capabilities:{id}:{capability_id}"),
            inference_method,
            0.90,
        );

        RecommendationCandidate {
            detected_application: detected_application(id, name, Some(id)),
            catalog_application: Some(CandidateCatalogApplication {
                id: id.to_string(),
                identifier: Some(format!("com.example.{id}")),
                name: name.to_string(),
                platform: "macos".to_string(),
                is_system: system_tool,
                is_free,
                is_local,
            }),
            capability_id: capability_id.to_string(),
            evidence: vec![strongest_evidence.clone()],
            strongest_evidence,
            system_tool,
            launch_availability: unknown_launch_availability(),
        }
    }

    fn unmatched_candidate(
        id: &str,
        name: &str,
        capability_id: &str,
        inference_method: &str,
    ) -> RecommendationCandidate {
        let strongest_evidence = evidence(
            &format!("{id}-evidence"),
            id,
            capability_id,
            "local_html",
            "help.html",
            inference_method,
            0.90,
        );

        RecommendationCandidate {
            detected_application: detected_application(id, name, None),
            catalog_application: None,
            capability_id: capability_id.to_string(),
            evidence: vec![strongest_evidence.clone()],
            strongest_evidence,
            system_tool: false,
            launch_availability: unknown_launch_availability(),
        }
    }

    fn candidate_with_independent_evidence(
        id: &str,
        name: &str,
        capability_id: &str,
    ) -> RecommendationCandidate {
        let strongest_evidence = evidence(
            &format!("{id}-curated-evidence"),
            id,
            capability_id,
            "curated_catalog",
            &format!("application_capabilities:{id}:{capability_id}"),
            "curated",
            0.90,
        );
        let documentation_evidence = evidence(
            &format!("{id}-documentation-evidence"),
            id,
            capability_id,
            "local_html",
            "help.html",
            "documentation_rule",
            0.85,
        );

        RecommendationCandidate {
            detected_application: detected_application(id, name, Some(id)),
            catalog_application: Some(CandidateCatalogApplication {
                id: id.to_string(),
                identifier: Some(format!("com.example.{id}")),
                name: name.to_string(),
                platform: "macos".to_string(),
                is_system: true,
                is_free: true,
                is_local: true,
            }),
            capability_id: capability_id.to_string(),
            evidence: vec![strongest_evidence.clone(), documentation_evidence],
            strongest_evidence,
            system_tool: true,
            launch_availability: unknown_launch_availability(),
        }
    }

    fn detected_application(
        id: &str,
        name: &str,
        application_id: Option<&str>,
    ) -> CandidateDetectedApplication {
        CandidateDetectedApplication {
            id: id.to_string(),
            application_id: application_id.map(str::to_string),
            identifier: Some(format!("com.example.{id}")),
            match_method: if application_id.is_some() {
                "identifier".to_string()
            } else {
                "unmatched".to_string()
            },
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: Some("1.0".to_string()),
            platform: "macos".to_string(),
            detected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn evidence(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        source_type: &str,
        source_reference: &str,
        inference_method: &str,
        confidence: f64,
    ) -> CandidateEvidence {
        CandidateEvidence {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            capability_id: capability_id.to_string(),
            source_type: source_type.to_string(),
            source_reference: source_reference.to_string(),
            evidence_text: format!("{inference_method} evidence for {capability_id}"),
            confidence,
            inference_method: inference_method.to_string(),
            collected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn unknown_launch_availability() -> CandidateLaunchAvailability {
        CandidateLaunchAvailability {
            status: CandidateLaunchAvailabilityStatus::Unknown,
            reason: "launch_target_not_persisted".to_string(),
        }
    }

    fn reason_kinds(explanation: &RecommendationExplanation) -> Vec<ExplanationReasonKind> {
        explanation
            .reasons
            .iter()
            .map(|reason| reason.kind)
            .collect()
    }

    fn explanation_text(explanation: &RecommendationExplanation) -> String {
        explanation
            .reasons
            .iter()
            .map(|reason| reason.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    fn assert_reason(
        explanation: &RecommendationExplanation,
        kind: ExplanationReasonKind,
        text: &str,
    ) {
        assert!(explanation
            .reasons
            .iter()
            .any(|reason| reason.kind == kind && reason.text == text));
    }

    fn assert_no_reason(explanation: &RecommendationExplanation, kind: ExplanationReasonKind) {
        assert!(explanation.reasons.iter().all(|reason| reason.kind != kind));
    }
}
