# Capability Discovery

This directory contains the dynamic capability discovery subsystem. It turns bounded local metadata and documentation into backend-validated capability evidence, and supports semantic intent retrieval over seeded and discovered capabilities.

## Files

- `analysis.rs`: bounded Local AI document analysis and evidence persistence.
- `canonicalization.rs`: mapping proposals to seeded or discovered canonical capabilities.
- `constants.rs`: model IDs, limits, thresholds, and inference method names.
- `document_text.rs`: bounded prompt input construction from metadata and chunks.
- `embeddings.rs`: capability embedding creation and cache reuse.
- `error.rs`: structured discovery errors.
- `mod.rs`: public module surface.
- `prompts.rs`: extraction and semantic shortlist prompts and parsers.
- `providers.rs`: Ollama trait adapters for extraction, embeddings, and resolver calls.
- `semantic_retrieval.rs`: vector retrieval, OOD safeguards, and optional shortlist resolution.
- `tests.rs`: unit and integration-style tests for discovery behavior.
- `types.rs`: shared records, requests, responses, and provider traits.
- `util.rs`: shared text, token, and ID helpers.
