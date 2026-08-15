# Backend Source

This directory contains the Rust backend for Local Tool Recommender. It owns platform scanning, Device Knowledge, persistence, Local AI integration, recommendation logic, and Tauri IPC commands.

## Files

- `application_capability_resolution.rs`: deterministic evidence resolution from curated mappings, metadata, and documentation rules.
- `application_evidence_collection.rs`: metadata and documentation collection for detected applications.
- `application_matching.rs`: matching detected applications to curated catalog entries.
- `candidate_resolution.rs`: lookup of real local candidates with persisted capability evidence.
- `detected_application_sync.rs`: reconciliation between scanned and persisted application inventory.
- `device_analysis.rs`: high-level device scan and enrichment scheduling orchestration.
- `device_knowledge.rs`: background enrichment state, progress, cancellation, and worker control.
- `document_knowledge.rs`: local documentation parsing, chunking, embedding, and indexing.
- `keyword_intent_engine.rs`: deterministic seeded Keyword Fast Path.
- `lib.rs`: backend module wiring and Tauri command registration.
- `local_ai.rs`: local Ollama status, generation, embeddings, and serialization gate.
- `main.rs`: Tauri application entry point.
- `query_normalization.rs`: deterministic query normalization and language/token extraction.
- `recommendation_explanation.rs`: user-facing recommendation reasons.
- `recommendation_pipeline.rs`: end-to-end recommendation flow.
- `recommendation_ranking.rs`: deterministic candidate ranking.
- `scan_diagnostics.rs`: diagnostic view data assembly.
- `capability_discovery/`: dynamic capability discovery and semantic retrieval.
- `commands/`: Tauri IPC command boundary.
- `database/`: SQLite schema, repository, records, and seed data.
- `platform/`: OS-specific adapters for application discovery and metadata.
