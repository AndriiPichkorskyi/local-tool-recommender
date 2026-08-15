// File overview: Ranks eligible local candidates with deterministic, explainable scoring factors.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde::Serialize;

use crate::candidate_resolution::{
    self, CandidateEvidence, CandidateResolutionResult, RecommendationCandidate,
};
use crate::database::Repository;

const MAX_RANKED_RECOMMENDATIONS: usize = 3;
const MAX_CORROBORATING_EVIDENCE_RECORDS: usize = 2;

pub const DEFAULT_RANKING_WEIGHTS: RankingWeights = RankingWeights {
    strongest_evidence: 70.0,
    evidence_method_quality: 10.0,
    corroborating_evidence: 5.0,
    system_tool: 8.0,
    catalog_free: 4.0,
    catalog_local: 3.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RankingWeights {
    pub strongest_evidence: f64,
    pub evidence_method_quality: f64,
    pub corroborating_evidence: f64,
    pub system_tool: f64,
    pub catalog_free: f64,
    pub catalog_local: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankedRecommendation {
    pub candidate: RecommendationCandidate,
    pub ranking_score: f64,
    pub factors: Vec<RankingFactor>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankingFactor {
    pub kind: RankingFactorKind,
    pub value: String,
    pub contribution: f64,
    pub source: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RankingFactorKind {
    CapabilityEvidence,
    EvidenceMethodQuality,
    CorroboratingEvidence,
    SystemTool,
    FreeStatus,
    LocalStatus,
    InstalledEligibility,
    EaseOfUse,
    RequiredFormat,
    LaunchAvailability,
}

pub(crate) fn rank_candidates(
    _capability_id: &str,
    candidates: Vec<RecommendationCandidate>,
) -> Vec<RankedRecommendation> {
    rank_candidates_with_weights(candidates, DEFAULT_RANKING_WEIGHTS)
}

pub(crate) fn resolve_and_rank_candidates(
    repository: &Repository,
    platform: &str,
    capability_id: &str,
) -> CandidateResolutionResult<Vec<RankedRecommendation>> {
    let candidates = candidate_resolution::resolve_candidates(repository, platform, capability_id)?;

    Ok(rank_candidates(capability_id, candidates))
}

fn rank_candidates_with_weights(
    candidates: Vec<RecommendationCandidate>,
    weights: RankingWeights,
) -> Vec<RankedRecommendation> {
    let mut ranked = candidates
        .into_iter()
        .map(|candidate| rank_candidate(candidate, weights))
        .collect::<Vec<_>>();

    ranked.sort_by(compare_ranked_recommendations);
    ranked.truncate(MAX_RANKED_RECOMMENDATIONS);

    ranked
}

fn rank_candidate(
    candidate: RecommendationCandidate,
    weights: RankingWeights,
) -> RankedRecommendation {
    let factors = ranking_factors(&candidate, weights);
    let ranking_score = round_score(
        factors
            .iter()
            .map(|factor| factor.contribution)
            .sum::<f64>(),
    );

    RankedRecommendation {
        candidate,
        ranking_score,
        factors,
    }
}

fn ranking_factors(
    candidate: &RecommendationCandidate,
    weights: RankingWeights,
) -> Vec<RankingFactor> {
    let strongest_evidence = &candidate.strongest_evidence;
    let strongest_evidence_contribution =
        round_score(strongest_evidence.confidence.clamp(0.0, 1.0) * weights.strongest_evidence);
    let method_quality = evidence_method_quality(&strongest_evidence.inference_method);
    let method_contribution = round_score(method_quality * weights.evidence_method_quality);
    let corroborating_count = corroborating_evidence_count(candidate);
    let corroborating_contribution = round_score(
        (corroborating_count as f64 / MAX_CORROBORATING_EVIDENCE_RECORDS as f64)
            * weights.corroborating_evidence,
    );
    let system_contribution = if candidate.system_tool {
        weights.system_tool
    } else {
        0.0
    };
    let free_contribution = if candidate
        .catalog_application
        .as_ref()
        .is_some_and(|application| application.is_free)
    {
        weights.catalog_free
    } else {
        0.0
    };
    let local_contribution = if candidate
        .catalog_application
        .as_ref()
        .is_some_and(|application| application.is_local)
    {
        weights.catalog_local
    } else {
        0.0
    };

    vec![
        RankingFactor {
            kind: RankingFactorKind::CapabilityEvidence,
            value: format!("{:.2}", strongest_evidence.confidence),
            contribution: strongest_evidence_contribution,
            source: "candidate.strongest_evidence.confidence".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::EvidenceMethodQuality,
            value: strongest_evidence.inference_method.clone(),
            contribution: method_contribution,
            source: "candidate.strongest_evidence.inference_method".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::CorroboratingEvidence,
            value: corroborating_count.to_string(),
            contribution: corroborating_contribution,
            source: "candidate.evidence independent source/method records".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::SystemTool,
            value: candidate.system_tool.to_string(),
            contribution: system_contribution,
            source: "applications.is_system via candidate.system_tool".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::FreeStatus,
            value: candidate
                .catalog_application
                .as_ref()
                .map(|application| application.is_free.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            contribution: free_contribution,
            source: if candidate.catalog_application.is_some() {
                "applications.is_free".to_string()
            } else {
                "unknown: no matched catalog application".to_string()
            },
        },
        RankingFactor {
            kind: RankingFactorKind::LocalStatus,
            value: candidate
                .catalog_application
                .as_ref()
                .map(|application| application.is_local.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            contribution: local_contribution,
            source: if candidate.catalog_application.is_some() {
                "applications.is_local".to_string()
            } else {
                "unknown: no matched catalog application".to_string()
            },
        },
        RankingFactor {
            kind: RankingFactorKind::InstalledEligibility,
            value: "detected_local_candidate".to_string(),
            contribution: 0.0,
            source: "candidate resolver eligibility condition".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::EaseOfUse,
            value: "unknown".to_string(),
            contribution: 0.0,
            source: "not represented in current persisted/domain data".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::RequiredFormat,
            value: "unknown".to_string(),
            contribution: 0.0,
            source: "not represented in current ranking input".to_string(),
        },
        RankingFactor {
            kind: RankingFactorKind::LaunchAvailability,
            value: format!("{:?}", candidate.launch_availability.status).to_lowercase(),
            contribution: 0.0,
            source: "candidate.launch_availability is currently unknown".to_string(),
        },
    ]
}

fn corroborating_evidence_count(candidate: &RecommendationCandidate) -> usize {
    let strongest_key = evidence_identity(&candidate.strongest_evidence);
    let independent_evidence = candidate
        .evidence
        .iter()
        .filter_map(|evidence| {
            let key = evidence_identity(evidence);

            (key != strongest_key).then_some(key)
        })
        .collect::<BTreeSet<_>>();

    independent_evidence
        .len()
        .min(MAX_CORROBORATING_EVIDENCE_RECORDS)
}

fn evidence_identity(evidence: &CandidateEvidence) -> (&str, &str, &str) {
    (
        evidence.inference_method.as_str(),
        evidence.source_type.as_str(),
        evidence.source_reference.as_str(),
    )
}

fn evidence_method_quality(inference_method: &str) -> f64 {
    match inference_method {
        "curated" => 1.0,
        "documentation_rule" => 0.85,
        "metadata_rule" => 0.80,
        _ => 0.0,
    }
}

fn compare_ranked_recommendations(
    left: &RankedRecommendation,
    right: &RankedRecommendation,
) -> Ordering {
    right
        .ranking_score
        .partial_cmp(&left.ranking_score)
        .unwrap_or(Ordering::Equal)
        .then_with(|| {
            right
                .candidate
                .strongest_evidence
                .confidence
                .partial_cmp(&left.candidate.strongest_evidence.confidence)
                .unwrap_or(Ordering::Equal)
        })
        .then_with(|| {
            evidence_method_quality(&right.candidate.strongest_evidence.inference_method)
                .partial_cmp(&evidence_method_quality(
                    &left.candidate.strongest_evidence.inference_method,
                ))
                .unwrap_or(Ordering::Equal)
        })
        .then_with(|| {
            normalized_application_name(&left.candidate.detected_application.name).cmp(
                &normalized_application_name(&right.candidate.detected_application.name),
            )
        })
        .then_with(|| {
            left.candidate
                .detected_application
                .id
                .cmp(&right.candidate.detected_application.id)
        })
}

fn normalized_application_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn round_score(score: f64) -> f64 {
    (score * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use std::path::PathBuf;

    use crate::candidate_resolution::{
        CandidateCatalogApplication, CandidateDetectedApplication, CandidateLaunchAvailability,
        CandidateLaunchAvailabilityStatus,
    };

    use super::*;

    #[test]
    fn stronger_capability_evidence_ranks_above_weaker_evidence() {
        let ranked = rank_candidates(
            "video.compress",
            vec![
                candidate("weak-tool", "Weak Tool", 0.60, "curated", false),
                candidate("strong-tool", "Strong Tool", 0.95, "curated", false),
            ],
        );

        assert_eq!(
            ranked_ids(&ranked),
            vec!["strong-tool".to_string(), "weak-tool".to_string()]
        );
    }

    #[test]
    fn system_preference_works_as_secondary_factor() {
        let ranked = rank_candidates(
            "screen.record",
            vec![
                candidate("third-party", "Third Party", 0.90, "curated", false),
                candidate("system-tool", "System Tool", 0.90, "curated", true),
            ],
        );

        assert_eq!(
            ranked_ids(&ranked),
            vec!["system-tool".to_string(), "third-party".to_string()]
        );
        assert_eq!(
            factor_contribution(&ranked[0], RankingFactorKind::SystemTool),
            DEFAULT_RANKING_WEIGHTS.system_tool
        );
    }

    #[test]
    fn stronger_relevance_can_outrank_weaker_system_tool_candidate() {
        let ranked = rank_candidates(
            "pdf.merge",
            vec![
                candidate("system-weak", "System Weak", 0.70, "curated", true),
                candidate(
                    "third-party-strong",
                    "Third Party Strong",
                    0.95,
                    "curated",
                    false,
                ),
            ],
        );

        assert_eq!(
            ranked[0].candidate.detected_application.id,
            "third-party-strong"
        );
        assert!(ranked[0].ranking_score > ranked[1].ranking_score);
    }

    #[test]
    fn unknown_free_status_contributes_nothing() {
        let ranked = rank_candidates(
            "image.resize",
            vec![unmatched_candidate(
                "unmatched-image-tool",
                "Unmatched Image Tool",
                0.85,
                "documentation_rule",
            )],
        );

        let factor = factor(&ranked[0], RankingFactorKind::FreeStatus);

        assert_eq!(factor.value, "unknown");
        assert_eq!(factor.contribution, 0.0);
    }

    #[test]
    fn explicit_catalog_free_status_can_contribute() {
        let ranked = rank_candidates(
            "image.resize",
            vec![candidate_with_catalog_flags(
                "catalog-image-tool",
                "Catalog Image Tool",
                0.85,
                "documentation_rule",
                false,
                true,
                true,
            )],
        );

        let factor = factor(&ranked[0], RankingFactorKind::FreeStatus);

        assert_eq!(factor.value, "true");
        assert_eq!(factor.contribution, DEFAULT_RANKING_WEIGHTS.catalog_free);
    }

    #[test]
    fn unknown_ease_of_use_contributes_nothing() {
        let ranked = rank_candidates(
            "files.archive",
            vec![candidate(
                "archive-tool",
                "Archive Tool",
                0.95,
                "curated",
                true,
            )],
        );

        let factor = factor(&ranked[0], RankingFactorKind::EaseOfUse);

        assert_eq!(factor.value, "unknown");
        assert_eq!(factor.contribution, 0.0);
    }

    #[test]
    fn unsupported_format_assumptions_are_not_invented() {
        let ranked = rank_candidates(
            "image.convert",
            vec![candidate(
                "image-tool",
                "Image Tool",
                0.95,
                "curated",
                false,
            )],
        );

        let factor = factor(&ranked[0], RankingFactorKind::RequiredFormat);

        assert_eq!(factor.value, "unknown");
        assert_eq!(factor.contribution, 0.0);
    }

    #[test]
    fn duplicate_evidence_cannot_artificially_inflate_score_without_bound() {
        let strongest = evidence(
            "duplicate-1",
            "tool",
            "pdf.merge",
            "curated_catalog",
            "same",
            "curated",
            0.95,
        );
        let mut test_candidate = candidate("tool", "Tool", 0.95, "curated", false);
        test_candidate.strongest_evidence = strongest.clone();
        test_candidate.evidence = vec![
            strongest.clone(),
            evidence(
                "duplicate-2",
                "tool",
                "pdf.merge",
                "curated_catalog",
                "same",
                "curated",
                0.95,
            ),
            evidence(
                "duplicate-3",
                "tool",
                "pdf.merge",
                "curated_catalog",
                "same",
                "curated",
                0.95,
            ),
        ];

        let ranked = rank_candidates("pdf.merge", vec![test_candidate]);

        assert_eq!(
            factor_contribution(&ranked[0], RankingFactorKind::CorroboratingEvidence),
            0.0
        );
    }

    #[test]
    fn multiple_independent_evidence_records_receive_bounded_bonus() {
        let strongest = evidence(
            "strongest",
            "tool",
            "files.archive",
            "curated_catalog",
            "mapping",
            "curated",
            0.85,
        );
        let mut test_candidate = candidate("tool", "Tool", 0.85, "curated", false);
        test_candidate.strongest_evidence = strongest.clone();
        test_candidate.evidence = vec![
            strongest,
            evidence(
                "docs",
                "tool",
                "files.archive",
                "local_html",
                "help.html",
                "documentation_rule",
                0.85,
            ),
            evidence(
                "metadata",
                "tool",
                "files.archive",
                "info_plist",
                "NSServices.0",
                "metadata_rule",
                0.80,
            ),
            evidence(
                "extra",
                "tool",
                "files.archive",
                "local_text",
                "readme.txt",
                "documentation_rule",
                0.85,
            ),
        ];

        let ranked = rank_candidates("files.archive", vec![test_candidate]);

        assert_eq!(
            factor_contribution(&ranked[0], RankingFactorKind::CorroboratingEvidence),
            DEFAULT_RANKING_WEIGHTS.corroborating_evidence
        );
    }

    #[test]
    fn equal_scores_have_deterministic_tie_breaking() {
        let first = rank_candidates(
            "system.info",
            vec![
                candidate("zulu-tool", "Zulu Tool", 0.85, "documentation_rule", false),
                candidate(
                    "alpha-tool",
                    "Alpha Tool",
                    0.85,
                    "documentation_rule",
                    false,
                ),
            ],
        );
        let second = rank_candidates(
            "system.info",
            vec![
                candidate(
                    "alpha-tool",
                    "Alpha Tool",
                    0.85,
                    "documentation_rule",
                    false,
                ),
                candidate("zulu-tool", "Zulu Tool", 0.85, "documentation_rule", false),
            ],
        );

        assert_eq!(
            ranked_ids(&first),
            vec!["alpha-tool".to_string(), "zulu-tool".to_string()]
        );
        assert_eq!(ranked_ids(&first), ranked_ids(&second));
    }

    #[test]
    fn zero_candidates_returns_empty_recommendations() {
        let ranked = rank_candidates("screen.capture", Vec::new());

        assert!(ranked.is_empty());
    }

    #[test]
    fn one_candidate_returns_one_recommendation() {
        let ranked = rank_candidates(
            "screen.capture",
            vec![candidate("screenshot", "Screenshot", 0.95, "curated", true)],
        );

        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].candidate.detected_application.id, "screenshot");
    }

    #[test]
    fn more_than_three_candidates_returns_exactly_top_three() {
        let ranked = rank_candidates(
            "image.convert",
            vec![
                candidate("first", "First", 0.99, "curated", false),
                candidate("second", "Second", 0.95, "curated", false),
                candidate("third", "Third", 0.90, "curated", false),
                candidate("fourth", "Fourth", 0.80, "curated", false),
            ],
        );

        assert_eq!(ranked.len(), 3);
        assert_eq!(
            ranked_ids(&ranked),
            vec![
                "first".to_string(),
                "second".to_string(),
                "third".to_string()
            ]
        );
    }

    #[test]
    fn same_input_always_produces_same_ordering_and_scores() {
        let input = vec![
            candidate("beta", "Beta", 0.90, "curated", false),
            candidate("alpha", "Alpha", 0.90, "curated", false),
            candidate("gamma", "Gamma", 0.80, "metadata_rule", true),
        ];

        let first = rank_candidates("files.archive", input.clone());
        let second = rank_candidates("files.archive", input);

        assert_eq!(first, second);
    }

    #[test]
    fn resolver_candidate_facts_are_preserved() {
        let input = vec![unmatched_candidate(
            "unmatched-tool",
            "Unmatched Tool",
            0.85,
            "documentation_rule",
        )];

        let ranked = rank_candidates("pdf.split", input.clone());

        assert_eq!(ranked[0].candidate, input[0]);
        assert_eq!(
            factor_contribution(&ranked[0], RankingFactorKind::InstalledEligibility),
            0.0
        );
    }

    #[test]
    fn ranking_uses_candidate_facts_without_llm_fuzzy_or_web_inputs() {
        let ranked = rank_candidates(
            "video.compress",
            vec![
                candidate(
                    "aaa-online-ai-video-suite",
                    "AAA Online AI Video Suite",
                    0.60,
                    "metadata_rule",
                    false,
                ),
                candidate("plain-tool", "Plain Tool", 0.95, "curated", false),
            ],
        );

        assert_eq!(ranked[0].candidate.detected_application.id, "plain-tool");
        assert!(ranked
            .iter()
            .flat_map(|recommendation| recommendation.factors.iter())
            .all(|factor| !factor.source.contains("llm") && !factor.source.contains("web")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_persisted_database_read_only_ranking_smoke() {
        let Some(database_path) = runtime_database_path() else {
            eprintln!("read-only ranking smoke skipped: HOME is not set");
            return;
        };

        if !database_path.exists() {
            eprintln!(
                "read-only ranking smoke skipped: runtime database does not exist at {}",
                database_path.display()
            );
            return;
        }

        let repository = match Repository::open_existing_read_only(&database_path) {
            Ok(repository) => repository,
            Err(error) => {
                eprintln!(
                    "read-only ranking smoke skipped: could not open {} read-only: {error}",
                    database_path.display()
                );
                return;
            }
        };

        let capability_id = "screen.record";
        let candidates =
            match candidate_resolution::resolve_candidates(&repository, "macos", capability_id) {
                Ok(candidates) => candidates,
                Err(error) => {
                    eprintln!("read-only ranking smoke skipped: {error}");
                    return;
                }
            };
        let ranked = rank_candidates(capability_id, candidates.clone());

        eprintln!(
            "read-only ranking smoke {capability_id} candidates before ranking: {}",
            candidate_summary(&candidates)
        );
        eprintln!(
            "read-only ranking smoke {capability_id} ranked output: {}",
            ranking_summary(&ranked)
        );

        assert!(ranked.len() <= MAX_RANKED_RECOMMENDATIONS);
    }

    fn candidate(
        id: &str,
        name: &str,
        confidence: f64,
        inference_method: &str,
        system_tool: bool,
    ) -> RecommendationCandidate {
        candidate_with_catalog_flags(
            id,
            name,
            confidence,
            inference_method,
            system_tool,
            true,
            true,
        )
    }

    fn candidate_with_catalog_flags(
        id: &str,
        name: &str,
        confidence: f64,
        inference_method: &str,
        system_tool: bool,
        is_free: bool,
        is_local: bool,
    ) -> RecommendationCandidate {
        let evidence = evidence(
            &format!("{id}-evidence"),
            id,
            "test.capability",
            "curated_catalog",
            &format!("application_capabilities:{id}"),
            inference_method,
            confidence,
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
            capability_id: "test.capability".to_string(),
            evidence: vec![evidence.clone()],
            strongest_evidence: evidence,
            system_tool,
            launch_availability: unknown_launch_availability(),
        }
    }

    fn unmatched_candidate(
        id: &str,
        name: &str,
        confidence: f64,
        inference_method: &str,
    ) -> RecommendationCandidate {
        let evidence = evidence(
            &format!("{id}-evidence"),
            id,
            "test.capability",
            "local_html",
            &format!("/Applications/{name}.app/Contents/Resources/help.html"),
            inference_method,
            confidence,
        );

        RecommendationCandidate {
            detected_application: detected_application(id, name, None),
            catalog_application: None,
            capability_id: "test.capability".to_string(),
            evidence: vec![evidence.clone()],
            strongest_evidence: evidence,
            system_tool: false,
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
            evidence_text: format!("{source_type} evidence for {capability_id}"),
            confidence,
            inference_method: inference_method.to_string(),
            collected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn unknown_launch_availability() -> CandidateLaunchAvailability {
        CandidateLaunchAvailability {
            status: CandidateLaunchAvailabilityStatus::Unknown,
            reason: candidate_resolution::LAUNCH_TARGET_NOT_PERSISTED_REASON.to_string(),
        }
    }

    fn ranked_ids(ranked: &[RankedRecommendation]) -> Vec<String> {
        ranked
            .iter()
            .map(|recommendation| recommendation.candidate.detected_application.id.clone())
            .collect()
    }

    fn factor(recommendation: &RankedRecommendation, kind: RankingFactorKind) -> &RankingFactor {
        recommendation
            .factors
            .iter()
            .find(|factor| factor.kind == kind)
            .expect("ranking factor should be present")
    }

    fn factor_contribution(recommendation: &RankedRecommendation, kind: RankingFactorKind) -> f64 {
        factor(recommendation, kind).contribution
    }

    #[cfg(target_os = "macos")]
    fn candidate_summary(candidates: &[RecommendationCandidate]) -> String {
        if candidates.is_empty() {
            return "none".to_string();
        }

        candidates
            .iter()
            .map(|candidate| {
                format!(
                    "{} [{} evidence, strongest {} {:.2}]",
                    candidate.detected_application.name,
                    candidate.evidence.len(),
                    candidate.strongest_evidence.inference_method,
                    candidate.strongest_evidence.confidence
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[cfg(target_os = "macos")]
    fn ranking_summary(ranked: &[RankedRecommendation]) -> String {
        if ranked.is_empty() {
            return "none".to_string();
        }

        ranked
            .iter()
            .map(|recommendation| {
                let factors = recommendation
                    .factors
                    .iter()
                    .filter(|factor| factor.contribution > 0.0)
                    .map(|factor| format!("{:?}+{:.2}", factor.kind, factor.contribution))
                    .collect::<Vec<_>>()
                    .join("/");

                format!(
                    "{} score {:.2} ({})",
                    recommendation.candidate.detected_application.name,
                    recommendation.ranking_score,
                    factors
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[cfg(target_os = "macos")]
    fn runtime_database_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
            )
        })
    }
}
