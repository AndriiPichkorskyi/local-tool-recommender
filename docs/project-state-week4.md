# Project State Snapshot - End of Week 4

This is a concise handoff snapshot for starting a new conversation after the Week 4 architecture changes. It summarizes the repository state inspected on 2026-08-11. It is not a replacement for `docs/architecture.md`.

## 1. Project Goal

Local Tool Recommender is a local-first Tauri desktop app for mapping a natural-language task to a real local/system tool available on the user's device. The engineering value is the separation of intent detection, local device analysis, evidence-backed capability discovery, deterministic candidate resolution, deterministic ranking, and explainable recommendations.

## 2. MVP Scope

Full MVP target: macOS. Windows and Linux are basic adapter targets only.

Core scope:

- Natural-language query input.
- Query normalization.
- Intent detection over supported canonical capabilities.
- Local application scanning and catalog matching.
- Metadata/documentation-backed capability evidence.
- Candidate resolution from detected local tools only.
- Deterministic ranking and explanation.
- Optional local AI for semantic retrieval and bounded documentation analysis.

Out of current implemented runtime scope: application launching, screen capture/OCR, online documentation fallback, background monitoring, cloud AI dependency, automatic installs, query history, and full Windows/Linux parity.

## 3. Technology Stack

- Frontend: React, TypeScript, Vite.
- Desktop shell: Tauri 2.
- Backend: Rust.
- Persistence: SQLite through `rusqlite`.
- Local AI runtime: optional Ollama HTTP API.
- Current local models: `qwen3:1.7b` for bounded generative resolution/extraction and `qwen3-embedding:0.6b` for semantic embeddings.

## 4. Current Implemented Features

User-facing:

- Compact command-palette input in `src/features/command-palette/CommandPalette.tsx`.
- Full backend recommendation query through `get_recommendations_for_query`.
- Result states for recommendations, unknown intent, known intent with no local candidates, semantic unavailable, loading, and errors.
- Recommendation display with backend ranking score, backend-generated reasons, availability badges, and disabled open action.

Developer/diagnostic:

- Device-analysis panel that runs `ensure_device_analysis` on load, can manually rescan, and can explicitly run bounded dynamic documentation analysis.
- Local AI status/setup panel for Ollama availability, compatible model selection, and explicit model pulls.
- Development-only IPC smoke badge in `App.tsx`.

Evaluation/research:

- Deterministic fixture validation for supported, OOD, ambiguous, dynamic, and recommendation scenarios.
- Historical closed-set local-model benchmark report.
- Intent engine comparison report.
- Ignored real Ollama smoke/evaluation tests.

## 5. Current Production Architecture

Runtime entry points are registered in `src-tauri/src/lib.rs` and implemented in `src-tauri/src/commands/mod.rs`.

Device analysis:

```text
ScanDiagnosticsPanel
-> ensure_device_analysis / force_device_analysis_rescan
-> device_analysis.rs
-> current PlatformAdapter scanner
-> detected_application_sync.rs
-> application_matching.rs
-> application_evidence_collection.rs
-> application_capability_resolution.rs
-> SQLite
```

Dynamic documentation analysis is explicit:

```text
Analyze docs button
-> analyze_dynamic_capabilities
-> capability_discovery.rs
-> OllamaProvider
-> validated proposals / canonical capabilities / embeddings / evidence
-> SQLite
```

Recommendation:

```text
CommandPalette query
-> src/services/tauri.ts
-> get_recommendations_for_query
-> recommendation_pipeline.rs
-> query_normalization.rs
-> keyword_intent_engine.rs
-> capability_discovery.rs semantic fallback if needed
-> candidate_resolution.rs
-> recommendation_ranking.rs
-> recommendation_explanation.rs
-> frontend result state
```

## 6. Current Database Model

Schema version: 8. Tables:

- Core catalog/recommendation: `capabilities`, `applications`, `application_capabilities`, `detected_applications`, `capability_evidence`, `capability_examples`.
- Dynamic capability support: `application_metadata`, `documentation_sources`, `capability_embeddings`, `documentation_analysis_state`.
- Cache/diagnostics/settings: `scan_state`, `application_settings`, `schema_migrations`.
- Planned/currently unused runtime surface: `application_instructions`.

`application_instructions` is seeded and tested but not used by the current visible recommendation flow.

## 7. Current Intent Routing

Production routing is keyword first:

```text
normalize query
-> KeywordIntentEngine over seeded capabilities
-> accepted seeded match?
   -> yes: keywordFastPath
   -> no: semantic retrieval over canonical capabilities
          -> high score + clear margin: semantic
          -> ambiguous shortlist: semanticShortlistResolver using Qwen
          -> low score/null: unknownIntent
          -> provider failure: semanticUnavailable
```

The old unconditional closed-set Qwen classifier remains in `local_model_intent.rs` for compatibility and historical benchmark tests. It is production-compiled but not called by the main recommendation pipeline.

## 8. Dynamic Capability Behavior

Dynamic analysis is not automatic at startup. It runs only when explicitly invoked through diagnostics. It:

- reads persisted local documentation sources plus bounded metadata;
- sends bounded source-aware input to Qwen through the provider boundary;
- rejects model-assigned persistent IDs;
- canonicalizes proposals against seeded/discovered capabilities;
- creates backend-owned `discovered.*` IDs only when needed;
- writes accepted evidence and embeddings to SQLite;
- tracks source hash/model/status in `documentation_analysis_state`.

## 9. Recommendation Result States

- `recommendations`: capability accepted, local evidence-backed candidates found, ranking/explanation returned.
- `unknownIntent`: no supported capability accepted after completed available checks.
- `noCandidates`: capability accepted, but no detected local application has persisted evidence for it.
- `semanticUnavailable`: keyword missed and semantic/local AI infrastructure could not complete.
- IPC errors: structured backend/platform errors, separate from normal negative result states.

## 10. Model Choices

- Recommended generative model: `qwen3:1.7b`.
- Embedding model: `qwen3-embedding:0.6b`.
- Ollama is optional and user-managed.
- The app does not install Ollama, pull models at startup, or require local AI for seeded keyword fast-path requests.

## 11. Important Measured Results

Historical closed-set benchmark (`docs/research/local-intent-model-evaluation.md`):

- Keyword baseline: 120/120 on the original supported dataset.
- `qwen3:1.7b`: 91/120, strongest measured local generative candidate.
- The benchmark did not evaluate general language understanding or OOD behavior.

Intent comparison (`docs/research/intent-engine-comparison.md`):

- Keyword supported accuracy: 120/120.
- Semantic/local supported accuracy: 106/120.
- Both rejected 24/24 OOD queries and had 12/12 acceptable ambiguous results in that run.
- Semantic/local median latency: 1166 ms; p95: 3365 ms.
- Ollama-reported combined model memory in that run: about 3.32 GB.

Dynamic capability smoke (`docs/research/dynamic-capability-discovery.md`):

- pgAdmin documentation smoke accepted 3 evidence records, created 2 discovered capabilities, reused 1 seeded capability, and kept `приготувати воду` as `unknownIntent`.

## 12. Known Limitations

- Launch targets are not persisted; recommendation action is disabled.
- Screen capture/OCR is not implemented.
- System-tool discovery is not implemented beyond catalog-matched detected applications.
- Windows/Linux metadata and documentation collectors are not implemented.
- Dynamic thresholds and ranking weights are not broadly calibrated.
- Local AI evidence has fixed MVP confidence and no special ranking-quality tier.
- The UI includes diagnostics and Local AI setup below the compact command palette, so it is not a pure Spotlight-only surface.

## 13. Deferred Work

- Application launch/instruction flow.
- Optional explicit screen OCR context.
- Better production/evaluation code separation.
- Optional extraction of legacy closed-set local-model benchmark code.
- Possible utility consolidation for stable IDs, HTML stripping, and documentation text handling.
- End-to-end diploma scenario validation.

## 14. Historical Architecture Decisions

The thesis history should preserve the real evolution:

```text
fixed seeded capabilities
-> deterministic Keyword Engine
-> closed-set Qwen classifier experiment
-> OOD failure discovered (`приготувати воду` -> nearest capability risk)
-> dynamic capability discovery and semantic retrieval
-> controlled Keyword vs semantic/local comparison
-> Keyword Fast Path + semantic fallback
```

Do not present the final hybrid architecture as if it existed from the beginning.

## 15. Things That Must Not Be Claimed

Do not claim:

- application launching works;
- screen OCR works;
- online documentation fallback works;
- Windows/Linux have full parity with macOS;
- local-model confidence is calibrated probability;
- ranking is AI-driven;
- evaluation fixtures are runtime knowledge;
- the 120-query benchmark proves broad natural-language understanding;
- dynamic capability extraction runs automatically for all installed apps;
- recommendations can include uninstalled tools.
