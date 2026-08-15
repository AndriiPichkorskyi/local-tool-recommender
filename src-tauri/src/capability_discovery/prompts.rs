// File overview: Builds Local AI prompts and parses structured extraction and shortlist responses.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{json, Value};

use super::constants::{EXTRACTION_PROMPT_SOURCE_ID, MAX_PROPOSALS_PER_SOURCE};
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{
    CapabilityExtractionRequest, CapabilityExtractionResponse, CapabilityProposal,
    SemanticCapabilityMatch, SemanticShortlistResolverRequest, SemanticShortlistResolverResponse,
};
use super::util::compact_whitespace;
use crate::local_ai::LocalModelGenerationMetrics;

pub(super) fn build_extraction_prompt(request: &CapabilityExtractionRequest) -> String {
    format!(
        "You extract local tool capabilities from one bounded local documentation chunk.\n\
Use only facts explicitly supported by the provided source text or metadata.\n\
Do not use general knowledge about the application. Do not infer unsupported behavior.\n\
Do not invent capabilities. Keep capability names and descriptions application-independent.\n\
A capability must be a user-performable operation or task. Do not extract menu labels,\n\
navigation labels, button names, headings, isolated nouns, release-note fragments, or documentation\n\
chrome unless the source text also explains what the user can do with them.\n\
Keep every JSON string concise: one short phrase for name and one sentence for description/evidence.\n\
Return structured JSON only. Do not assign persistent IDs.\n\
Return at most {MAX_PROPOSALS_PER_SOURCE} proposals. If the source does not explicitly support any user-task capability, return an empty proposals array.\n\n\
Source id: {}\n\
Source type: {}\n\
Source title: {}\n\
Chunk index: {}\n\
Detected application name: {}\n\
Bounded metadata:\n{}\n\n\
Bounded document chunk text:\n{}",
        EXTRACTION_PROMPT_SOURCE_ID,
        request.documentation_source.source_type,
        request
            .documentation_source
            .title
            .as_deref()
            .unwrap_or("untitled"),
        request.document_chunk.chunk_index,
        request.detected_application.name,
        request.metadata_summary,
        request.document_chunk.text
    )
}

pub(super) fn build_extraction_json_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "proposals": {
                "type": "array",
                "maxItems": MAX_PROPOSALS_PER_SOURCE,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "name": { "type": "string", "maxLength": 80 },
                        "description": { "type": "string", "maxLength": 220 },
                        "evidenceSummary": { "type": "string", "maxLength": 260 },
                        "sourceId": { "type": "string" }
                    },
                    "required": ["name", "description", "evidenceSummary", "sourceId"]
                }
            }
        },
        "required": ["proposals"]
    })
}

pub(super) fn parse_extraction_response(
    response: &str,
    expected_source_id: &str,
    metrics: Option<LocalModelGenerationMetrics>,
) -> CapabilityDiscoveryResult<CapabilityExtractionResponse> {
    let parsed =
        serde_json::from_str::<ModelCapabilityExtractionResponse>(response).map_err(|error| {
            CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!("invalid extraction JSON: {error}"),
            }
        })?;
    let proposals = parsed
        .proposals
        .into_iter()
        .filter_map(|proposal| validated_proposal(proposal, expected_source_id))
        .take(MAX_PROPOSALS_PER_SOURCE)
        .collect::<Vec<_>>();

    Ok(CapabilityExtractionResponse { proposals, metrics })
}

fn validated_proposal(
    proposal: ModelCapabilityProposal,
    expected_source_id: &str,
) -> Option<CapabilityProposal> {
    let name = compact_whitespace(&proposal.name);
    let description = compact_whitespace(&proposal.description);
    let evidence_summary = compact_whitespace(&proposal.evidence_summary);
    let source_id = compact_whitespace(&proposal.source_id);

    if name.is_empty()
        || description.is_empty()
        || evidence_summary.is_empty()
        || source_id != expected_source_id
    {
        return None;
    }

    Some(CapabilityProposal {
        name,
        description,
        evidence_summary,
        source_id,
    })
}

pub(super) fn build_shortlist_resolver_prompt(
    request: &SemanticShortlistResolverRequest,
) -> String {
    let candidates = request
        .candidates
        .iter()
        .map(|candidate| {
            format!(
                "- {}: {} {}",
                candidate.capability_id, candidate.name, candidate.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "You resolve a user query against only the provided semantic shortlist.\n\
Choose one capabilityId from the shortlist only when it clearly matches, otherwise return null.\n\
Return null when the request is vague, underspecified, a greeting, placeholder, or probe phrase, or does not contain enough task information to choose confidently.\n\
Do not invent capabilities. Do not use application data. Return JSON only.\n\n\
Original query: {}\n\
Normalized query: {}\n\
Detected language: {:?}\n\n\
Shortlist:\n{}",
        request.query.original, request.query.normalized, request.query.language, candidates
    )
}

pub(super) fn build_shortlist_resolver_json_schema(
    candidates: &[SemanticCapabilityMatch],
) -> Value {
    let candidate_ids = candidates
        .iter()
        .map(|candidate| candidate.capability_id.clone())
        .collect::<Vec<_>>();

    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "capabilityId": {
                "anyOf": [
                    { "type": "string", "enum": candidate_ids },
                    { "type": "null" }
                ]
            }
        },
        "required": ["capabilityId"]
    })
}

pub(super) fn parse_shortlist_resolver_response(
    response: &str,
    candidates: &[SemanticCapabilityMatch],
    metrics: Option<LocalModelGenerationMetrics>,
) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
    let parsed =
        serde_json::from_str::<ModelShortlistResolverResponse>(response).map_err(|error| {
            CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!("invalid shortlist resolver JSON: {error}"),
            }
        })?;
    let candidate_ids = candidates
        .iter()
        .map(|candidate| candidate.capability_id.as_str())
        .collect::<HashSet<_>>();

    if let Some(capability_id) = parsed.capability_id.as_deref() {
        if !candidate_ids.contains(capability_id) {
            return Err(CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!(
                    "shortlist resolver returned capability outside shortlist: {capability_id}"
                ),
            });
        }
    }

    Ok(SemanticShortlistResolverResponse {
        capability_id: parsed.capability_id,
        metrics,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelCapabilityExtractionResponse {
    #[serde(default)]
    proposals: Vec<ModelCapabilityProposal>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelCapabilityProposal {
    name: String,
    description: String,
    evidence_summary: String,
    source_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelShortlistResolverResponse {
    capability_id: Option<String>,
}
