# Project State Snapshot - Post Week 4 Cleanup

Date: 2026-08-11.

This is the primary handoff snapshot for starting Week 5 in a new Codex or
ChatGPT conversation. It supersedes `docs/project-state-week4.md` as the
current handoff, but the Week 4 snapshot remains historical context.

## 1. Project Goal

Local Tool Recommender is a local-first Tauri desktop app that maps a
natural-language task to a real local/system tool available on the user's
device. The engineering value is the modular path from intent detection to
evidence-backed local recommendations.

## 2. MVP Scope

Full MVP target: macOS. Windows and Linux keep basic discovery adapters only.

Implemented core:

- natural-language query input;
- query normalization;
- keyword-first hybrid intent routing;
- local application scanning and catalog matching;
- macOS metadata/documentation collection;
- persisted capability evidence;
- dynamic documentation capability analysis by explicit diagnostic action;
- semantic retrieval for keyword misses;
- candidate resolution, deterministic ranking, and deterministic explanation.

Not implemented runtime scope:

- application launching;
- visible instruction flow;
- screen capture/OCR;
- online documentation fallback;
- background monitoring;
- cloud AI dependency;
- automatic installs;
- query/feedback history;
- full Windows/Linux parity.

## 3. Technology Stack

- Frontend: React, TypeScript, Vite.
- Desktop shell: Tauri 2.
- Backend: Rust.
- Persistence: SQLite through `rusqlite`.
- Optional local AI runtime: Ollama HTTP API.
- Current local models: `qwen3:1.7b` for bounded generation/resolution and
  `qwen3-embedding:0.6b` for embeddings.

## 4. Current User-Facing Behavior

The visible `CommandPalette` lets the user enter a task and calls the backend
recommendation pipeline. The UI shows:

- recommendations with backend score and backend-generated reasons;
- `unknownIntent`;
- `noCandidates`;
- `semanticUnavailable`;
- loading and error states;
- disabled open action because launch targets are not persisted yet.

Diagnostics and Local AI setup remain visible for development/diploma
verification.

## 5. Current Device-Analysis Flow

```text
Scan diagnostics / rescan
-> device_analysis.rs
-> PlatformAdapter scanner
-> detected_application_sync.rs
-> application_matching.rs
-> application_evidence_collection.rs
-> application_capability_resolution.rs
-> SQLite
```

The scan cache is SQLite-backed through `scan_state`. A successful full scan
updates the cache marker only after discovery, sync, metadata/documentation
collection, and deterministic evidence resolution succeed.

## 6. Current Recommendation Flow

```text
CommandPalette query
-> get_recommendations_for_query
-> recommendation_pipeline.rs
-> query_normalization.rs
-> keyword_intent_engine.rs
-> capability_discovery semantic fallback if keyword misses
-> candidate_resolution.rs
-> recommendation_ranking.rs
-> recommendation_explanation.rs
-> frontend result state
```

## 7. Dynamic Capability Discovery Flow

Dynamic analysis is explicit through diagnostics, not automatic:

```text
persisted docs/metadata
-> capability_discovery::analysis
-> local_ai::OllamaProvider structured generation
-> backend validation
-> canonicalization
-> discovered/seeded capability reuse
-> capability_evidence
-> capability_embeddings
-> documentation_analysis_state
```

## 8. Module Responsibility Map

Frontend:

- `src/features/command-palette/CommandPalette.tsx`: main compact query UI.
- `src/features/recommendations`: real pipeline recommendation display.
- `src/features/diagnostics/ScanDiagnosticsPanel.tsx`: device-analysis
  diagnostics and explicit dynamic analysis.
- `src/features/local-model/LocalModelStatusPanel.tsx`: optional Ollama setup.
- `src/services/tauri.ts`: typed IPC wrappers.
- `src/types/ipc.ts`: frontend IPC DTOs.

Rust runtime:

- `src-tauri/src/local_ai.rs`: optional Ollama runtime infrastructure.
- `src-tauri/src/capability_discovery/`: dynamic extraction,
  canonicalization, embeddings, semantic retrieval, prompts, document text, and
  focused tests.
- `src-tauri/src/recommendation_pipeline.rs`: query orchestration.
- `src-tauri/src/candidate_resolution.rs`: local evidence-backed candidates.
- `src-tauri/src/recommendation_ranking.rs`: deterministic ranking.
- `src-tauri/src/recommendation_explanation.rs`: deterministic reasons.
- `src-tauri/src/application_capability_resolution.rs`: curated/metadata/doc
  rules to capability evidence.
- `src-tauri/src/device_analysis.rs`: scan cache and scan orchestration.
- `src-tauri/src/database`: schema, repository, seed data.
- `src-tauri/src/platform`: platform boundary and adapters.

Evaluation/test-only:

- `src-tauri/tests/evaluation/evaluation_methodology.rs`
- `src-tauri/tests/evaluation/intent_engine_comparison.rs`
- `src-tauri/tests/evaluation/intent_evaluation_dataset.rs`
- `src-tauri/tests/evaluation/capability_discovery_real_smoke.rs`
- `src-tauri/tests/evaluation/legacy_closed_set_intent.rs`

## 9. SQLite Schema Overview

Schema version: 8.

Tables:

- catalog/recommendation: `capabilities`, `applications`,
  `application_capabilities`, `detected_applications`, `capability_evidence`,
  `capability_examples`;
- dynamic support: `application_metadata`, `documentation_sources`,
  `capability_embeddings`, `documentation_analysis_state`;
- cache/settings: `scan_state`, `application_settings`, `schema_migrations`;
- planned/deferred: `application_instructions`.

No cleanup migration was created.

## 10. Current Intent Routing

```text
normalize query
-> KeywordIntentEngine over seeded capabilities
-> accepted seeded match?
   -> yes: keywordFastPath
   -> no: semantic retrieval over canonical capabilities
          -> clear high score: semantic
          -> ambiguous shortlist: qwen semanticShortlistResolver
          -> low score/null: unknownIntent
          -> provider failure: semanticUnavailable
```

The legacy closed-set Qwen classifier is no longer production-compiled. It is
preserved in `src-tauri/tests/evaluation/legacy_closed_set_intent.rs`.

## 11. Recommendation Result States

- `recommendations`: capability accepted and local evidence-backed candidates
  ranked/explained.
- `unknownIntent`: no supported capability accepted.
- `noCandidates`: capability accepted, no eligible detected local evidence.
- `semanticUnavailable`: keyword missed and semantic/local AI infrastructure
  could not complete.

Do not merge these states.

## 12. Current Local Models

- Generative/resolver/extraction model: `qwen3:1.7b`.
- Embedding model: `qwen3-embedding:0.6b`.
- Ollama is optional and user-managed.
- The app does not install Ollama, pull at startup, or require Local AI for
  keyword-fast-path queries.

## 13. Important Measured Results

Historical closed-set benchmark:

- Keyword baseline: 120/120 on the original supported dataset.
- `qwen3:1.7b`: 91/120, best measured local generative candidate in that run.

Intent comparison:

- Keyword supported accuracy: 120/120.
- Semantic/local supported accuracy: 106/120.
- Both rejected 24/24 OOD queries.
- Semantic/local median latency: 1166 ms; p95: 3365 ms.

Dynamic capability smoke:

- pgAdmin documentation smoke accepted 3 evidence records, created 2
  discovered capabilities, reused 1 seeded capability, and kept
  `приготувати воду` as `unknownIntent`.

## 14. Evaluation/Test Organization

Production modules keep focused unit tests. Evaluation datasets, comparison
reports, ignored real-Ollama smokes, and legacy closed-set classifier history
live under `src-tauri/tests/evaluation`.

Evaluation data is not runtime knowledge.

## 15. Known Limitations

- Launch targets are not persisted.
- Recommendation open action is disabled.
- Screen capture/OCR is not implemented.
- System-tool discovery is not implemented beyond catalog-matched apps.
- Windows/Linux metadata and documentation collectors are not implemented.
- Dynamic thresholds and ranking weights are not broadly calibrated.
- Local-AI documentation evidence uses fixed MVP confidence.
- Diagnostics are still visible in the main app.

## 16. Deferred Features

- Minimal safe application launch/instruction flow.
- Optional explicit screen OCR context.
- Final end-to-end diploma scenario.
- Final evaluation and screenshots/demo.
- Optional helper consolidation with stable-output tests.

## 17. Historical Architecture Evolution

```text
fixed seeded capabilities
-> deterministic Keyword Engine
-> closed-set Qwen classifier experiment
-> OOD failure discovered
-> dynamic capability discovery / semantic retrieval
-> controlled Keyword vs semantic/local comparison
-> Keyword Fast Path + semantic fallback
```

Do not present the final hybrid architecture as if it existed from the start.

## 18. Week 5 Starting Point

Start from the cleaned module map. Prefer remaining MVP product behavior over
another architecture rewrite. The most likely next implementation area is a
minimal safe launch/instruction path if still required by the diploma scope.

## 19. Claims That Must Not Be Made In The Diploma

Do not claim:

- application launching works;
- screen OCR works;
- online documentation fallback works;
- Windows/Linux have full parity with macOS;
- local-model confidence is calibrated probability;
- ranking is AI-driven;
- evaluation fixtures are runtime knowledge;
- the 120-query benchmark proves broad natural-language understanding;
- dynamic extraction runs automatically for all installed apps;
- recommendations can include uninstalled tools.
