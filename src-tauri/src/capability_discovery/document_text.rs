// File overview: Formats bounded metadata and document chunk text for capability extraction prompts.

use super::constants::CAPABILITY_EXTRACTION_MODEL_ID;
use super::error::CapabilityDiscoveryResult;
use super::types::CapabilityProposal;
use super::util::limit_chars;
use crate::database::Repository;
use crate::document_knowledge;

pub(crate) fn bounded_metadata_summary(
    repository: &Repository,
    detected_application_id: &str,
    limit: usize,
) -> CapabilityDiscoveryResult<String> {
    document_knowledge::structured_metadata_summary(repository, detected_application_id, limit)
}

pub(super) fn bounded_evidence_text(proposal: &CapabilityProposal) -> String {
    limit_chars(
        &format!(
            "Local AI extraction with {CAPABILITY_EXTRACTION_MODEL_ID} from document chunk {}: {}",
            proposal.source_id, proposal.evidence_summary
        ),
        600,
    )
}
