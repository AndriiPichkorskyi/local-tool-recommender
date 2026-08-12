# Week 4 Codebase Architecture And Complexity Audit

Date inspected: 2026-08-11.

Scope: documentation-only audit after Week 4. No production code was refactored, no runtime behavior was changed, no files were deleted, and `AGENTS.md` was not modified.

## 1. Executive Summary

The current system is a real end-to-end local recommendation MVP foundation, not just a UI mock. The primary user can enter a task, the frontend calls a Rust recommendation pipeline, the backend normalizes the query, routes through the keyword-first hybrid intent path, resolves only persisted local evidence-backed candidates, ranks deterministically, generates structured explanations, and returns explicit result states.

The codebase has also accumulated Week 1-4 history. That history is valuable for the thesis, but some of it now lives too close to production modules:

- `local_model_intent.rs` still production-compiles the old closed-set classifier and uses `#![allow(dead_code)]`, although the main recommendation path no longer calls it.
- `capability_discovery.rs` combines dynamic extraction, canonicalization, embeddings, semantic retrieval, Qwen shortlist resolution, file/document text reading, hashing, and large tests in one 3039-line file.
- `intent_engine_comparison.rs` is test-only by module configuration, but it is a 2306-line report generator embedded under `src-tauri/src`.
- Several production files contain large co-located fixture builders, ignored real-AI smoke tests, or read-only real-device smoke tests.
- Some planned surfaces exist without current runtime use: `application_instructions`, `InstructionPanel`, `PermissionDialog`, and `src/types/recommendations.ts`.

The main architecture is still understandable and mostly aligned with the project rules: frontend does not access SQLite, SQLite is centralized behind the repository, device analysis and recommendation are separate, ranking is deterministic, and evaluation datasets are not runtime knowledge. The best cleanup path is incremental separation, not a rewrite.

## 2. Current Architecture

### Actual Current Product

Implemented MVP functionality:

- The visible command palette accepts a natural-language task.
- The query is sent through `src/services/tauri.ts` to `get_recommendations_for_query`.
- Rust returns one of `recommendations`, `unknownIntent`, `noCandidates`, or `semanticUnavailable`.
- Recommendations, when present, show backend ranking score, backend explanation reasons, availability badges, and a disabled open action.
- Device analysis scans the local platform when the scan cache is missing/stale or when the user manually rescans.
- macOS scanning, matching, metadata/documentation collection, deterministic evidence resolution, candidate resolution, ranking, and explanation are implemented.
- Windows and Linux have basic application discovery adapters only.

Developer/diagnostic functionality:

- `ScanDiagnosticsPanel` loads persisted diagnostics and can force a rescan.
- The same panel can explicitly run bounded dynamic capability analysis over persisted documentation sources.
- `LocalModelStatusPanel` shows Ollama status, compatible models, selected/recommended models, and explicit download actions.
- `App.tsx` shows a development-only IPC smoke badge.
- Several read-only real-device smoke tests exist in Rust modules.

Evaluation/research functionality:

- Fixture datasets under `evaluation/` cover supported intent, OOD, ambiguous, dynamic capability scenarios, and recommendation scenarios.
- `evaluation/results/intent-engine-comparison-2026-08-11/` contains committed run artifacts.
- `docs/research/` contains historical and methodological reports.
- `evaluation_methodology.rs`, `intent_engine_comparison.rs`, and `intent_evaluation_dataset.rs` are test-only modules through `#[cfg(test)]` in `lib.rs`.
- Ignored real Ollama tests remain for explicit local runs.

Planned but not currently implemented:

- Application launching from recommendations.
- Persisted launch target kind.
- System-tool discovery beyond catalog-matched detected applications.
- Screen capture/OCR.
- Online official documentation fallback.
- Windows/Linux metadata and documentation extraction.
- Proposal review UI or background dynamic-analysis job.
- Full end-to-end diploma scenario verification.

Do not infer implementation from the existence of types/components alone. `InstructionPanel`, `PermissionDialog`, and `application_instructions` exist but are not part of the current visible runtime flow.

### Device Analysis Runtime Path

| Stage                             | Main file                                                                        | Input                                              | Output                                       | SQLite tables                                                                                                                                                                                                                         | Trigger                                                                                           |
| --------------------------------- | -------------------------------------------------------------------------------- | -------------------------------------------------- | -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| Diagnostics load/cache decision   | `src-tauri/src/device_analysis.rs`                                               | `Repository`, current `PlatformAdapter`            | `ScanDiagnostics` or full scan               | `scan_state`, diagnostics reads                                                                                                                                                                                                       | Automatic on `ScanDiagnosticsPanel` mount through `ensureDeviceAnalysis`; explicit through Rescan |
| Platform scan                     | `src-tauri/src/platform/macos.rs`, `windows.rs`, `linux.rs`                      | Bounded platform locations                         | `ApplicationDiscoveryReport`                 | None directly                                                                                                                                                                                                                         | During full device analysis                                                                       |
| Catalog matching                  | `src-tauri/src/application_matching.rs`                                          | discovered apps, catalog apps                      | `DetectedApplicationMatch`                   | reads `applications` through caller                                                                                                                                                                                                   | During full device analysis                                                                       |
| Sync/prune detected apps          | `src-tauri/src/detected_application_sync.rs`                                     | matches, platform                                  | persisted detected app records               | reads `applications`; writes/prunes `detected_applications`                                                                                                                                                                           | During full device analysis                                                                       |
| Clear old collected data          | `database/repository.rs`                                                         | platform                                           | platform-scoped cleanup                      | deletes `capability_evidence`, `documentation_sources`, `application_metadata`; cascades analysis state through docs                                                                                                                  | During full device analysis                                                                       |
| Metadata/documentation collection | `src-tauri/src/application_evidence_collection.rs`, `platform/macos_metadata.rs` | persisted detected apps                            | metadata/docs summary                        | writes `application_metadata`, `documentation_sources`                                                                                                                                                                                | During full device analysis; macOS only currently                                                 |
| Deterministic evidence resolution | `src-tauri/src/application_capability_resolution.rs`                             | persisted apps plus catalog mappings/metadata/docs | capability evidence summary                  | reads `application_capabilities`, `application_metadata`, `documentation_sources`; writes `capability_evidence`; validates `capabilities`                                                                                             | During full device analysis                                                                       |
| Successful cache marker           | `src-tauri/src/device_analysis.rs`                                               | completed pipeline                                 | scan state                                   | writes `scan_state`                                                                                                                                                                                                                   | Only after full scan succeeds                                                                     |
| Diagnostics aggregation           | `src-tauri/src/scan_diagnostics.rs`                                              | platform/cache state                               | UI diagnostics DTO                           | reads `detected_applications`, `applications`, `capability_evidence`, `capabilities`, `documentation_analysis_state`, `capability_embeddings`                                                                                         | After ensure/rescan/load                                                                          |
| Dynamic documentation analysis    | `src-tauri/src/capability_discovery.rs`                                          | persisted docs/metadata, Ollama provider           | accepted proposals/evidence/embeddings/state | reads `documentation_sources`, `application_metadata`, `documentation_analysis_state`, `capabilities`, `capability_embeddings`; writes `capabilities`, `capability_evidence`, `capability_embeddings`, `documentation_analysis_state` | Explicit `Analyze docs` action only                                                               |

Important behavior:

- `ensure_device_analysis` reuses SQLite cache when fresh.
- `force_device_analysis_rescan` always scans.
- A failed automatic refresh preserves a previous valid cache when one exists.
- Dynamic analysis is not part of automatic scanning or startup.

### Query And Recommendation Runtime Path

| Stage                  | File/function                                                                                    | Decision                                                                                                                                      |
| ---------------------- | ------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Submit                 | `CommandPalette.submitQuery`                                                                     | Empty query is rejected in React; non-empty query calls backend.                                                                              |
| IPC                    | `src/services/tauri.ts::getRecommendationsForQuery` -> `commands::get_recommendations_for_query` | Opens repository and gets current platform adapter.                                                                                           |
| Normalize              | `recommendation_pipeline.rs` -> `query_normalization::normalize_query`                           | Produces original, normalized text, language, and tokens.                                                                                     |
| Build keyword engine   | `keyword_intent_engine_from_repository`                                                          | Loads seeded capabilities from `list_capability_details` and examples from `capability_examples`.                                             |
| Keyword Fast Path      | `resolve_intent` and `keyword_fast_path_is_eligible`                                             | Accepted keyword match becomes `keywordFastPath` only if the matched capability exists and has origin `seeded`.                               |
| Semantic fallback      | `capability_discovery::classify_intent_with_semantic_retrieval_outcome`                          | Runs only after keyword miss. Ensures embeddings, embeds query, searches canonical capabilities.                                              |
| Semantic accept/reject | same module                                                                                      | Below `SEMANTIC_MIN_SCORE` -> `unknownIntent`; high score plus clear margin -> `semantic`; ambiguous shortlist -> Qwen resolver.              |
| Qwen shortlist         | `SemanticShortlistResolverProvider` implemented by `OllamaProvider`                              | Resolver can return only one shortlist ID or null. Invalid/outside shortlist becomes unknown. Provider failure becomes `semanticUnavailable`. |
| Capability context     | `capability_context`                                                                             | Looks up matched capability record for UI context.                                                                                            |
| Candidate resolution   | `candidate_resolution::resolve_candidates`                                                       | Validates capability ID and reads persisted evidence joined to detected apps for current platform. Empty list is normal `noCandidates`.       |
| Ranking                | `recommendation_ranking::rank_candidates`                                                        | Deterministic top 3 max, no LLM, no fabrication.                                                                                              |
| Explanation            | `recommendation_explanation::explain_ranked_recommendations`                                     | Deterministic English/Ukrainian reasons from strongest evidence and positive ranking factors.                                                 |
| Frontend state         | `CommandPalette` and `recommendationPresentation.js`                                             | Renders `recommendations`, `unknownIntent`, `noCandidates`, `semanticUnavailable`, and thrown IPC errors separately.                          |

Result states:

- `recommendations`: intent accepted, local evidence-backed candidates exist, ranking/explanation returned.
- `unknownIntent`: semantic check completed or keyword-only path concluded no supported capability; ranking not run.
- `noCandidates`: capability accepted; candidate resolver found no local detected evidence-backed tools.
- `semanticUnavailable`: keyword missed and semantic/local AI infrastructure failed before a supported/unsupported decision.
- Errors: repository/intent/candidate errors become structured IPC errors.

## 3. Codebase And Module Map

Approximate size bands: small <300 LOC, medium 300-800 LOC, large 800-1500 LOC, very large >1500 LOC.

| Path                                                 | Responsibility                                                                                             |             Size | Direct project dependencies                                                        | Classification                                       | Clarity                                            |
| ---------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ---------------: | ---------------------------------------------------------------------------------- | ---------------------------------------------------- | -------------------------------------------------- |
| `src-tauri/src/lib.rs`                               | Tauri setup, database init, seed, command registration                                                     |         81 small | `database`, `commands`                                                             | Production                                           | Clear                                              |
| `src-tauri/src/commands/mod.rs`                      | IPC command handlers and error mapping                                                                     |       438 medium | Most backend services                                                              | Production + tests                                   | Clear but could grow                               |
| `src-tauri/src/device_analysis.rs`                   | Scan cache and full device-analysis orchestration                                                          |        887 large | platform, sync, evidence, capability resolver, diagnostics, repository             | Production + tests + real-device smoke               | Clear, slightly broad                              |
| `src-tauri/src/platform/mod.rs`                      | Platform trait, shared platform types/errors                                                               |       445 medium | platform adapters                                                                  | Production                                           | Clear; includes future launch/permission contracts |
| `src-tauri/src/platform/macos.rs`                    | Bounded `.app` scanning                                                                                    |       409 medium | platform types, `plist`                                                            | Production + tests                                   | Clear                                              |
| `src-tauri/src/platform/macos_metadata.rs`           | macOS `Info.plist` metadata and local doc discovery                                                        |        919 large | platform evidence types, `plist`                                                   | Production + tests                                   | Mixed scanner/parser responsibility                |
| `src-tauri/src/platform/windows.rs`                  | Basic uninstall-registry scanner                                                                           |       589 medium | platform types, Win32 API on Windows                                               | Production + tests                                   | Clear but hand-written platform detail             |
| `src-tauri/src/platform/linux.rs`                    | Basic `.desktop` scanner/parser                                                                            |       584 medium | platform types, filesystem                                                         | Production + tests                                   | Clear but hand-written parser                      |
| `src-tauri/src/application_matching.rs`              | Deterministic discovered-app to catalog matching                                                           |       670 medium | database models, platform records                                                  | Production + tests                                   | Clear                                              |
| `src-tauri/src/detected_application_sync.rs`         | Persist/prune detected apps after matching                                                                 |       481 medium | matching, repository, platform records                                             | Production + tests                                   | Clear                                              |
| `src-tauri/src/application_evidence_collection.rs`   | Collect and persist app metadata/docs                                                                      |       591 medium | macOS metadata collector, repository                                               | Production + tests + real-device smoke               | Clear                                              |
| `src-tauri/src/application_capability_resolution.rs` | Convert curated mappings and deterministic evidence rules into `capability_evidence`                       |       1047 large | repository models                                                                  | Production + tests + real-device smoke               | Mixed rules, doc reading, hashing                  |
| `src-tauri/src/capability_discovery.rs`              | Dynamic extraction, canonicalization, embeddings, semantic retrieval, shortlist resolver, doc text reading |  3039 very large | repository, keyword engine, local model constants, query normalization             | Production + extensive tests + ignored real-AI smoke | Mixed hotspot                                      |
| `src-tauri/src/query_normalization.rs`               | Unicode/text/language/token normalization                                                                  |       333 medium | ICU4X, whatlang, rust-stemmers                                                     | Production + tests                                   | Clear                                              |
| `src-tauri/src/keyword_intent_engine.rs`             | Deterministic keyword/rule engine and seeded rules                                                         |  2230 very large | query normalization, evaluation fixture in tests                                   | Production + tests                                   | Production logic clear; file large due rules/tests |
| `src-tauri/src/local_model_intent.rs`                | Ollama provider, local model status/pull/select, legacy closed-set classifier, benchmark                   |  2154 very large | repository, keyword engine, reqwest                                                | Production + tests + ignored benchmark               | Mixed legacy/runtime/provider                      |
| `src-tauri/src/recommendation_pipeline.rs`           | End-to-end query orchestration                                                                             |  1617 very large | normalization, keyword engine, semantic discovery, candidate, ranking, explanation | Production + extensive tests + ignored smoke         | Production logic clear; tests dominate             |
| `src-tauri/src/candidate_resolution.rs`              | Evidence-backed local candidate resolver                                                                   |        869 large | repository models                                                                  | Production + tests + read-only smoke                 | Clear                                              |
| `src-tauri/src/recommendation_ranking.rs`            | Deterministic ranking factors/score/tie-breaks                                                             |        950 large | candidate resolver, repository for helper command                                  | Production + tests + read-only smoke                 | Clear; includes future zero factors                |
| `src-tauri/src/recommendation_explanation.rs`        | Deterministic explanation reasons/templates                                                                |        862 large | ranking, query language                                                            | Production + tests                                   | Clear but duplicates capability labels             |
| `src-tauri/src/scan_diagnostics.rs`                  | Aggregated diagnostics DTOs                                                                                |       623 medium | repository, capability discovery constants                                         | Production + tests + smoke                           | Clear                                              |
| `src-tauri/src/database/repository.rs`               | All SQLite repository operations                                                                           |  2185 very large | schema/models                                                                      | Production + tests                                   | Clear but broad                                    |
| `src-tauri/src/database/schema.rs`                   | Schema v8 and additive migrations                                                                          |       283 medium | rusqlite                                                                           | Production + indirect tests                          | Clear                                              |
| `src-tauri/src/database/seed.rs`                     | Seed capabilities/apps/examples/instructions                                                               |        807 large | repository/models                                                                  | Production startup + tests                           | Clear; seed scope broad                            |
| `src-tauri/src/database/mod.rs`                      | DB path/init and debug smoke helpers                                                                       |        184 small | Tauri, repository                                                                  | Production + debug-only smoke                        | Clear                                              |
| `src-tauri/src/evaluation_methodology.rs`            | Fixture schemas and deterministic evaluation validation                                                    |       1040 large | candidate/ranking/explanation/repository                                           | Test-only module                                     | Clear but belongs outside production source tree   |
| `src-tauri/src/intent_engine_comparison.rs`          | Keyword vs semantic/local comparison and report generator                                                  |  2306 very large | pipeline, capability discovery, provider, fixtures                                 | Test-only module with ignored real run               | Mixed evaluation/reporting                         |
| `src-tauri/src/intent_evaluation_dataset.rs`         | 120-query fixture sanity test                                                                              |         98 small | serde_json                                                                         | Test-only module                                     | Clear                                              |
| `src/features/command-palette/CommandPalette.tsx`    | Main query UI and result state switching                                                                   | 193 small/medium | Tauri service, presentation helpers, diagnostics/local model panels                | Production UI                                        | Clear                                              |
| `src/features/diagnostics/ScanDiagnosticsPanel.tsx`  | Device analysis diagnostics/rescan/analyze docs                                                            |       481 medium | Tauri service, IPC types                                                           | Diagnostic UI                                        | Clear but dominant screen footprint                |
| `src/features/local-model/LocalModelStatusPanel.tsx` | Ollama setup/status/selection/pull UI                                                                      |       329 medium | Tauri service, opener plugin                                                       | Setup/diagnostic UI                                  | Clear                                              |
| `src/features/recommendations/*`                     | Recommendation list/item/presentation/test                                                                 |        655 total | IPC types                                                                          | Production UI + frontend tests                       | Mostly clear; JS helper duplicates some labels     |
| `src/features/instructions/InstructionPanel.tsx`     | Instruction UI for legacy recommendation shape                                                             |         42 small | `types/recommendations.ts`                                                         | Planned/legacy                                       | Unmounted                                          |
| `src/features/screen-analysis/PermissionDialog.tsx`  | Permission dialog for planned screen OCR                                                                   |         39 small | Button                                                                             | Planned                                              | Unmounted                                          |
| `src/types/recommendations.ts`                       | Old fixed recommendation/domain shape                                                                      |         36 small | None                                                                               | Legacy/planned                                       | Not aligned with current IPC result shape          |

## 4. Complexity Hotspots

Five largest source files by LOC:

| File                                        |  LOC | Audit finding                                                                                                                                                                  | Recommendation                                                                          |
| ------------------------------------------- | ---: | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------- |
| `src-tauri/src/capability_discovery.rs`     | 3039 | Combines provider traits, extraction, canonicalization, embeddings, semantic retrieval, file reading, hashing, prompt/schema parsing, fixtures, and ignored real Ollama smoke. | Split production submodules and move real-AI smoke/evaluation helpers out later.        |
| `src-tauri/src/intent_engine_comparison.rs` | 2306 | Test-only, but large evaluation/report generator under production source tree.                                                                                                 | Move to dedicated evaluation/integration harness when cleanup starts.                   |
| `src-tauri/src/keyword_intent_engine.rs`    | 2230 | Production keyword engine plus large seeded rule tables and tests.                                                                                                             | Keep engine; consider moving rules/tests to submodules only if editing becomes painful. |
| `src-tauri/src/database/repository.rs`      | 2185 | Central repository owns all tables and many test/count helpers.                                                                                                                | Split repository by domain after schema stabilizes; do not replace with ORM.            |
| `src-tauri/src/local_model_intent.rs`       | 2154 | Ollama provider/status plus old closed-set classifier and benchmark. Uses `#![allow(dead_code)]`.                                                                              | Extract/remove legacy closed-set path after thesis evidence is preserved.               |

Other notable large files:

- `recommendation_pipeline.rs` (1617): production orchestration is short, tests/smoke are large.
- `application_capability_resolution.rs` (1047): deterministic rules plus documentation reading/parsing and hashing.
- `evaluation_methodology.rs` (1040): test-only but large and better suited for an evaluation module tree.
- `recommendation_ranking.rs` (950) and `recommendation_explanation.rs` (862): clear responsibilities, many tests.
- `platform/macos_metadata.rs` (919): hand-written metadata/doc collector.

## 5. Legacy Architecture Leftovers

| Historical approach                   | Current implementation                                                                                         | Classification                                                     | Notes                                                                                                           |
| ------------------------------------- | -------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------- |
| Seeded fixed capability catalog       | `database/seed.rs`, `capabilities`, `capability_examples`, `application_capabilities`                          | Still required                                                     | Seeded IDs remain the stable MVP baseline.                                                                      |
| Keyword Engine                        | `keyword_intent_engine.rs`; built in `recommendation_pipeline.rs`                                              | Still required                                                     | Production fast path and deterministic baseline.                                                                |
| Closed-set Qwen classifier            | `local_model_intent::classify_intent_with_local_model*`, prompt/schema/validation, benchmark tests             | Compatibility/research; obsolete candidate for production deletion | Production-compiled because `local_model_intent.rs` is compiled; not called by `get_recommendations_for_query`. |
| Semantic-first routing                | Historical comparison in `intent_engine_comparison.rs`; trace helpers in `capability_discovery.rs` under tests | Required only for evaluation/history                               | Main runtime is no longer semantic-first.                                                                       |
| Dynamic semantic capability retrieval | `capability_discovery::semantic_retrieve` and hybrid fallback                                                  | Still required                                                     | Needed for discovered capabilities and keyword misses.                                                          |
| Keyword Fast Path + semantic fallback | `recommendation_pipeline.rs::resolve_intent`                                                                   | Current production path                                            | Correct current architecture.                                                                                   |
| 120-query dataset                     | `evaluation/intent-dataset/queries.json`; included only under `#[cfg(test)]` modules/tests                     | Evaluation/test-only                                               | Not runtime knowledge.                                                                                          |

Specific closed-set reachability finding:

- `local_model_intent.rs` is production-compiled and starts with `#![allow(dead_code)]`.
- The old `classify_intent_with_local_model` and fallback wrapper are public within the crate but have no non-test callers in `src-tauri/src`.
- Runtime commands use `local_model_intent.rs` for Ollama status, selection, pull, structured generation, embeddings, and provider traits indirectly through `OllamaProvider`.
- Therefore the old classifier is not runtime-reachable from the visible recommendation command, but it is not fully separated from production compilation.

## 6. Duplicate Or Overlapping Responsibilities

Concrete overlaps that matter:

| Area                                | Examples                                                                                                                                                                                                                                                      | Assessment                                                                                                       |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| Intent orchestration                | `recommendation_pipeline::resolve_intent`; `capability_discovery::classify_intent_with_semantic_retrieval_outcome`; test-only `classify_intent_with_semantic_retrieval_trace`; legacy `local_model_intent::classify_intent_with_local_model_fallback`         | Real overlap. Production path is split sensibly, but legacy and traced paths duplicate routing semantics.        |
| Capability validation               | `KeywordIntentEngine::new` validates rules/examples; `candidate_resolution::resolve_candidates` validates capability existence; `local_model_intent::validate_local_model_classification`; `capability_discovery` validates proposals/shortlist IDs           | Mostly justified trust-boundary validation. Do not centralize blindly.                                           |
| Capability lookup                   | `list_capabilities`, `list_capability_details`, `get_capability`, `capability_exists`, origin counts                                                                                                                                                          | Some duplication from different DTO needs. Could be tightened later.                                             |
| Text normalization                  | `query_normalization.rs`; `application_matching::normalize_application_name`; `recommendation_ranking::normalized_application_name`; `capability_discovery::normalize_text`, `token_set`, `slugify`; `application_capability_resolution::normalize_rule_text` | Mixed. Query/app/capability normalization are different domains, but whitespace/lowercase helpers repeat.        |
| Provenance/inference method mapping | Evidence creation in `application_capability_resolution.rs` and `capability_discovery.rs`; method quality in `recommendation_ranking.rs`; source text in `recommendation_explanation.rs`                                                                      | Real stringly-typed overlap. A small evidence-method enum/value helper would reduce drift.                       |
| Ollama HTTP communication           | `local_model_intent::OllamaProvider`                                                                                                                                                                                                                          | No duplicate production Ollama client found. Centralization is good.                                             |
| SQLite access                       | `database/repository.rs`                                                                                                                                                                                                                                      | No direct SQLite access outside repository/schema found. Centralization is good, though the repository is large. |
| Frontend/backend state mapping      | Rust enums in pipeline/ranking/explanation; manual TS types in `src/types/ipc.ts`; UI state union in `CommandPalette`; display helpers in `recommendationPresentation.js`                                                                                     | Expected Tauri boundary duplication. Risk is manual drift.                                                       |
| Evaluation metrics                  | `evaluation_methodology.rs` and `intent_engine_comparison.rs` both parse fixtures and compute/report metrics                                                                                                                                                  | Evaluation-only duplication. Good candidate for shared evaluation helpers outside production source.             |
| Documentation parsing               | `application_capability_resolution.rs` and `capability_discovery.rs` both read bounded text, traverse docs, strip HTML, and define similar file/depth/byte limits                                                                                             | Real production overlap. Good P1 consolidation candidate.                                                        |
| Stable IDs/hashing                  | `detected_application_sync.rs`, `application_evidence_collection.rs`, `application_capability_resolution.rs`, `capability_discovery.rs` each have local `stable_record_id`/`hex_encode` or stable hash helpers                                                | Real repeated utility pattern. Consolidate carefully to avoid changing IDs accidentally.                         |
| JSON structured output parsing      | `local_model_intent.rs` and `capability_discovery.rs` both build JSON schemas and parse model JSON                                                                                                                                                            | Similar mechanism, different schemas. Could share schema helpers, but not urgent.                                |

Not duplication:

- Candidate resolution and ranking both touch candidates, but their responsibilities are separated correctly.
- Application matching and query normalization both normalize text, but they normalize different domains with different safety requirements.

## 7. Production Vs Evaluation Separation

What is clean:

- `evaluation_methodology.rs`, `intent_engine_comparison.rs`, and `intent_evaluation_dataset.rs` are imported only under `#[cfg(test)]` in `lib.rs`.
- The evaluation datasets are included through `include_str!` only inside tests or `#[cfg(test)]` modules.
- The main recommendation pipeline does not load `evaluation/intent-dataset/queries.json`.
- Real model evaluations are marked `#[ignore]`.

What is less clean:

- Large test/evaluation modules live under `src-tauri/src` instead of an evaluation/integration test area.
- `local_model_intent.rs` mixes runtime Ollama provider/status with legacy closed-set classifier and benchmark tests.
- `capability_discovery.rs` mixes runtime dynamic capability code with ignored real-AI smoke setup/helpers.
- Several real macOS read-only smoke tests are ordinary `#[test]` and skip conditionally; they still make normal test intent harder to reason about.
- Committed evaluation result JSON files are very large relative to source files, especially `comparison-summary.json` and `supported-results.json`.

Recommended cleaner boundary:

- Keep deterministic unit tests near modules.
- Move real Ollama smoke/evaluation runners to a dedicated ignored integration/evaluation target.
- Move report generation out of production module tree.
- Keep committed datasets under `evaluation/`, but avoid production modules needing test-only fixture constants.

## 8. Database Complexity

Schema version: 8. Current tables:

| Table                          | Classification                                                | Current read/write status                                                                                        |
| ------------------------------ | ------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `schema_migrations`            | Migration infrastructure                                      | Used by schema tests and migration runner.                                                                       |
| `capabilities`                 | Core MVP + dynamic support                                    | Seeded at startup; read by intent, candidate validation, diagnostics; written by dynamic discovery.              |
| `applications`                 | Core MVP catalog                                              | Seeded at startup; read by matching, candidate joins, diagnostics.                                               |
| `application_capabilities`     | Core MVP catalog evidence seed                                | Seeded; read by deterministic capability resolver.                                                               |
| `detected_applications`        | Core MVP + scan cache                                         | Written by scanner sync; read by candidates and diagnostics.                                                     |
| `application_metadata`         | Dynamic capability support                                    | Written by macOS metadata collection; read by deterministic rules, dynamic analysis, diagnostics indirectly.     |
| `documentation_sources`        | Dynamic capability support                                    | Written by doc collector; read by deterministic doc rules, dynamic analysis.                                     |
| `capability_evidence`          | Core MVP recommendation evidence                              | Written by deterministic resolver and dynamic analysis; read by candidates/diagnostics.                          |
| `capability_embeddings`        | Dynamic semantic support                                      | Written/read by semantic retrieval and diagnostics.                                                              |
| `documentation_analysis_state` | Dynamic analysis cache/diagnostics                            | Written/read by dynamic analysis and diagnostics.                                                                |
| `capability_examples`          | Core intent support                                           | Seeded; read to build Keyword Engine.                                                                            |
| `application_instructions`     | Planned instruction support; questionable for current runtime | Seeded and tested; not read by current visible recommendation flow except test-only `find_test_recommendations`. |
| `scan_state`                   | Diagnostics/cache                                             | Written after successful full scan; read by cache policy and diagnostics.                                        |
| `application_settings`         | Settings                                                      | Stores selected local model; read/write by local model commands.                                                 |

Questionable or redundant items:

- `application_instructions` is ahead of current runtime. Keep history/schema, but do not claim instructions are implemented in the visible product.
- `find_test_recommendations` joins `application_instructions`; it is test-only and not the current runtime recommendation path.
- Launch target kind exists in scanner memory but is not persisted, so candidate launch availability is always unknown. This is an honest limitation, not a schema bug.
- Repository count methods are mostly test/diagnostic/seed support. They are not harmful, but they contribute to repository size.

No evidence found that core dynamic tables are completely unused. `application_metadata`, `documentation_sources`, `capability_embeddings`, and `documentation_analysis_state` are all read by implemented runtime or diagnostics paths.

## 9. Dependency And Library Opportunities

Current direct dependencies:

- Rust: 10 normal dependencies plus 1 build dependency.
- npm: 4 runtime dependencies and 17 dev dependencies.

Meaningful opportunities only:

| Area                      | Current custom implementation                                           | Possible library                                                                                                                                                                                                      | Maintenance/license notes                                                                                                                                                                         | Code replaced                                                                                                 | Worth it?                                                                                                             |
| ------------------------- | ----------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| Ollama client             | `local_model_intent::OllamaProvider` over blocking `reqwest`            | [`ollama-rs`](https://docs.rs/crate/ollama-rs/latest)                                                                                                                                                                 | Current docs.rs shows 0.3.6 with recent 2026 releases and broad dependencies; official Ollama README lists Ollama-rs as a Rust SDK. Crate uses a license file and ecosystem mirrors identify MIT. | Could replace parts of tags/generate/embed/pull/status code, but not project-specific validation/status DTOs. | Keep custom for MVP. `ollama-rs` brings async/Tokio and broad chat/tool APIs; current provider is small and tailored. |
| Stable hashing/hex        | Repeated `stable_record_id`, `hex_encode`, FNV-style `stable_hash`      | [`sha2`](https://docs.rs/sha2/latest/sha2/) plus `hex`                                                                                                                                                                | `sha2` is RustCrypto, Apache-2.0/MIT, mature.                                                                                                                                                     | Around 50-100 LOC plus stronger deterministic hashes.                                                         | P1/P2 only if done carefully. Changing existing IDs/hashes can invalidate caches.                                     |
| Timestamp parsing         | Manual SQLite timestamp parser in `device_analysis.rs`                  | [`time`](https://github.com/time-rs/time)                                                                                                                                                                             | Active project, Apache-2.0/MIT, recent 2026 activity.                                                                                                                                             | Around 60 LOC and date edge cases.                                                                            | P2. Useful if more time logic appears; not urgent for bounded SQLite timestamps.                                      |
| Linux `.desktop` parsing  | Hand-written parser in `platform/linux.rs`                              | [`freedesktop-desktop-entry`](https://docs.rs/freedesktop-desktop-entry/latest/freedesktop_desktop_entry/) or [`freedesktop_entry_parser`](https://docs.rs/freedesktop_entry_parser/latest/freedesktop_entry_parser/) | `freedesktop-desktop-entry` is MPL-2.0 and has desktop-entry APIs; `freedesktop_entry_parser` is also MPL-2.0 in Fedora packaging.                                                                | Could replace parser portions of ~584-line Linux adapter.                                                     | P2. Linux scope is basic; license/footprint and launch-safety filtering reduce payoff.                                |
| HTML to text              | Duplicate `strip_html_tags` and bounded local doc reading               | [`html2text`](https://docs.rs/crate/html2text/latest/source/Cargo.toml)                                                                                                                                               | MIT; depends on `html5ever`, `tendril`, `thiserror`, optional `nom`; maintained enough for current versions.                                                                                      | Could replace naive tag stripping and improve entities/text extraction.                                       | P1/P2 if documentation accuracy becomes important; footprint is larger than current simple stripper.                  |
| JSON schema generation    | Manual `serde_json::json!` schemas in local-model and discovery modules | `schemars`                                                                                                                                                                                                            | Already a dependency of `ollama-rs`, but not currently in this app.                                                                                                                               | Some schema-building code.                                                                                    | Not worth adding now; schemas are small and intentionally hand-controlled.                                            |
| SQLite abstraction        | Large `rusqlite` repository                                             | `sqlx`, Diesel, SeaORM                                                                                                                                                                                                | Larger dependencies and architecture shift.                                                                                                                                                       | Could restructure queries but not reduce domain complexity.                                                   | Do not adopt for MVP. `rusqlite` is sufficient.                                                                       |
| Vector search             | JSON vectors + normalize/dot product in Rust                            | vector DB / ndarray                                                                                                                                                                                                   | Catalog is small; vector DB would add operational complexity.                                                                                                                                     | Minimal code.                                                                                                 | Keep custom.                                                                                                          |
| Language/stemming/Unicode | `whatlang`, `rust-stemmers`, ICU4X already used                         | N/A                                                                                                                                                                                                                   | Already using maintained libraries where value is high.                                                                                                                                           | N/A                                                                                                           | Keep.                                                                                                                 |

## 10. Platform Complexity

The platform boundary is aligned with the project rules:

- OS-specific code is behind `PlatformAdapter`.
- macOS scanner and metadata collector are implemented.
- Windows/Linux discovery is basic and isolated.
- React does not perform platform scanning.

Potential over-generalization:

- `PlatformAdapter` includes `discover_system_tools`, `launch_application`, and `check_permission` contracts before real implementations exist.
- `LaunchTarget` is captured in scanner output but not persisted, so it currently cannot power recommendations.
- Windows/Linux adapters contain non-trivial parser/registry code despite basic scope.

Assessment:

- Keep the platform trait; it documents safe future boundaries and is not large.
- Do not expand Windows/Linux further before macOS MVP behavior is finished.
- Avoid adding rich parity abstractions for Windows/Linux metadata/docs unless the diploma scope explicitly changes.

## 11. Test And Evaluation Complexity

Approximate counts from source inspection:

- Rust source files: 30.
- Rust tests: about 268 `#[test]` functions.
- Ignored real Ollama tests: 4.
- Frontend test file: 1 Node test file with 13 tests.
- Evaluation fixture/result files: 15 under `evaluation/`, about 30,565 LOC total, mostly committed JSON result artifacts.

Test categories:

- Unit tests: co-located in most Rust modules.
- Fixture validation: `evaluation_methodology.rs`, `intent_evaluation_dataset.rs`.
- Integration-like frozen scenarios: `evaluation_methodology.rs`.
- Ignored real-AI smoke/benchmarks: `local_model_intent.rs`, `capability_discovery.rs`, `recommendation_pipeline.rs`, `intent_engine_comparison.rs`.
- Real-device smoke tests: several macOS read-only or scanner smoke tests in production modules.
- Frontend display/state tests: `recommendationPresentation.test.mjs`.

Organization is strong for regression safety but heavy for source readability. The main simplification should be moving evaluation runners and ignored real-AI tests, not deleting meaningful coverage.

## 12. UI Complexity

Current UI still has a compact command-palette core, but the visible screen also includes diagnostics and Local AI setup below it. That is useful for development and thesis demonstration, but less pure than a Spotlight/Raycast-style MVP.

Main user-facing components:

- `CommandPalette.tsx`.
- `RecommendationList.tsx`.
- `RecommendationItem.tsx`.
- `recommendationPresentation.js`.

Diagnostic/developer components:

- `ScanDiagnosticsPanel.tsx`.
- `LocalModelStatusPanel.tsx`.
- `ipcSmokeCheck.ts` plus dev badge.

Planned/unmounted components:

- `InstructionPanel.tsx`.
- `PermissionDialog.tsx`.

State duplication:

- Backend pipeline status is duplicated as TypeScript types and a frontend UI union.
- `recommendationPresentation.js` hardcodes labels for seeded capabilities, while dynamic capabilities fall back to backend names/IDs.
- `src/types/recommendations.ts` is a legacy fixed recommendation shape not aligned with the current IPC pipeline.

UI simplification candidates:

- Hide diagnostics/Local AI behind a collapsible developer section after MVP demo needs are satisfied.
- Convert `recommendationPresentation.js` to TypeScript or keep as JS only if current Node test setup is intentional.
- Remove or quarantine legacy instruction/screen-analysis components if not used before final MVP.

## 13. Simplification Candidates

Prioritized table:

| Priority | Candidate                                                                                                                                             | Files affected                                                                                                                  | Expected complexity reduction | Behavioral risk                                    | Thesis/MVP impact                                        | Recommended action                                                                              |
| -------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ----------------------------- | -------------------------------------------------- | -------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| P0       | Mark `src/types/recommendations.ts` and `InstructionPanel` as legacy/planned, then remove or quarantine later if no launch/instruction card uses them | `src/types/recommendations.ts`, `src/features/instructions/InstructionPanel.tsx`                                                | Small but clean               | Low if unmounted                                   | Prevents claiming instruction flow is implemented        | Remove/quarantine in cleanup card after confirming no planned dependency                        |
| P0       | Preserve architecture-doc discrepancy about frontend explanations                                                                                     | `docs/architecture.md` later                                                                                                    | Clarity                       | None                                               | Avoids stale docs                                        | Update architecture doc in a docs-only follow-up; current code does display explanation reasons |
| P1       | Extract legacy closed-set classifier/benchmark from runtime provider module                                                                           | `local_model_intent.rs`, possible new test/eval module                                                                          | Medium/high                   | Medium; provider code shares structs               | Keeps thesis history while reducing production dead code | Split after final report references are stable                                                  |
| P1       | Split `capability_discovery.rs` by responsibility                                                                                                     | `capability_discovery.rs`                                                                                                       | High readability gain         | Medium; many tests                                 | Makes Week 5+ work safer                                 | Incremental split: providers/semantic/extraction/canonicalization/text utils/tests              |
| P1       | Move evaluation/report generators out of `src-tauri/src`                                                                                              | `intent_engine_comparison.rs`, `evaluation_methodology.rs`, ignored tests                                                       | High source clarity           | Low/medium                                         | Cleaner production/evaluation boundary                   | Move to integration/evaluation targets without changing metrics                                 |
| P1       | Consolidate documentation text extraction helpers                                                                                                     | `application_capability_resolution.rs`, `capability_discovery.rs`                                                               | Medium                        | Medium; evidence hashes and source text may change | Improves dynamic discovery maintainability               | Extract shared helper first; avoid behavior changes until tests protect it                      |
| P1       | Centralize evidence method strings/quality/source labels                                                                                              | `application_capability_resolution.rs`, `capability_discovery.rs`, `recommendation_ranking.rs`, `recommendation_explanation.rs` | Medium                        | Low/medium                                         | Reduces provenance drift                                 | Add small enum/helper; do not alter ranking weights initially                                   |
| P2       | Split `database/repository.rs` by domain                                                                                                              | `database/repository.rs`, imports                                                                                               | Medium readability            | Medium                                             | Easier schema evolution                                  | Do after MVP schema stabilizes; no ORM rewrite                                                  |
| P2       | Replace manual timestamp parsing with `time` crate                                                                                                    | `device_analysis.rs`, Cargo                                                                                                     | Small                         | Low if tested                                      | Better correctness                                       | Only if more time logic appears                                                                 |
| P2       | Replace Linux desktop parser with crate                                                                                                               | `platform/linux.rs`, Cargo                                                                                                      | Medium                        | Medium/license review                              | Better spec coverage                                     | Optional; Linux scope is basic                                                                  |
| P2       | Replace naive HTML stripping with `html2text`                                                                                                         | doc parsing modules, Cargo                                                                                                      | Small/medium; better output   | Medium; extraction behavior changes                | Better evidence extraction                               | Evaluate with fixtures before adopting                                                          |
| P2       | Consolidate stable hashing/hex utilities                                                                                                              | several Rust modules                                                                                                            | Small/medium                  | Medium if IDs change                               | Cleaner utilities                                        | Only preserve existing outputs or migrate consciously                                           |
| Keep     | Keyword Engine seeded rule approach                                                                                                                   | `keyword_intent_engine.rs`                                                                                                      | N/A                           | N/A                                                | Central to measured Week 4 decision                      | Keep; maybe split tests/rules only                                                              |
| Keep     | Candidate resolver/ranking/explanation separation                                                                                                     | candidate/ranking/explanation modules                                                                                           | N/A                           | N/A                                                | Core thesis architecture                                 | Keep                                                                                            |
| Keep     | SQLite repository boundary                                                                                                                            | database modules                                                                                                                | N/A                           | N/A                                                | Frontend/backend boundary                                | Keep; split, not replace                                                                        |
| Keep     | Optional Ollama provider boundary                                                                                                                     | `local_model_intent.rs`, `capability_discovery.rs` traits                                                                       | N/A                           | N/A                                                | Testability and local AI isolation                       | Keep, but remove legacy classifier from it                                                      |

## 14. Risks

- Simplifying stable IDs or hashes can invalidate persisted cache/evidence identities.
- Moving legacy local-model code too early may erase useful thesis history.
- Replacing custom parsers/libraries may change evidence extraction behavior and benchmark comparability.
- Hiding diagnostics too soon may make Week 5/6 verification harder.
- Expanding dynamic capability work before cleanup can make `capability_discovery.rs` harder to maintain.
- Treating `noCandidates` as `unknownIntent` would break an important product invariant.
- Claiming frontend instruction/launch/OCR support would be inaccurate.

## 15. Recommended Cleanup Order

1. Documentation-only alignment: update architecture status discrepancies and link this audit/snapshot.
2. Quarantine or remove unmounted legacy frontend types/components after confirming no active launch/instruction card depends on them.
3. Extract evaluation/report-generation code from production source tree while keeping deterministic tests.
4. Split `capability_discovery.rs` into focused submodules without changing behavior.
5. Split `local_model_intent.rs` into runtime Ollama provider/status and legacy closed-set evaluation code.
6. Consolidate provenance/evidence method constants and doc text helpers.
7. Consider repository/domain split after the schema stops changing.
8. Only then evaluate optional library replacements for HTML parsing, timestamp parsing, or Linux desktop parsing.

## 16. What Should Not Be Simplified

- Do not remove the Keyword Engine. It is the measured fast path and deterministic baseline.
- Do not merge intent detection with ranking.
- Do not let semantic similarity or Qwen output rank applications.
- Do not bypass `capability_evidence` for recommendations.
- Do not recommend curated-only uninstalled applications.
- Do not remove explicit `unknownIntent`, `noCandidates`, and `semanticUnavailable` states.
- Do not move SQLite access into React.
- Do not remove evaluation fixtures or historical reports merely to reduce file count.
- Do not reduce Windows/Linux adapters below basic bounded discovery unless the diploma scope changes.

## 17. Objective Project Shape

Descriptive indicators:

| Indicator                                             |        Value |
| ----------------------------------------------------- | -----------: |
| Rust source files under `src-tauri/src`               |           30 |
| Approximate Rust LOC under `src-tauri/src`            |       26,895 |
| Frontend source files under `src`                     |           23 |
| Approximate frontend LOC under `src`                  |        2,577 |
| Approximate Rust + frontend/config source LOC counted |       29,575 |
| SQLite tables including migrations                    |           14 |
| Direct Rust normal dependencies                       |           10 |
| Rust build dependencies                               |            1 |
| Direct npm runtime dependencies                       |            4 |
| Direct npm dev dependencies                           |           17 |
| Rust `#[test]` functions                              |    about 268 |
| Ignored real-Ollama tests                             |            4 |
| Frontend Node tests                                   |           13 |
| Evaluation fixture/result LOC                         | about 30,565 |

Largest relevant source files:

1. `src-tauri/src/capability_discovery.rs` - 3039 LOC.
2. `src-tauri/src/intent_engine_comparison.rs` - 2306 LOC.
3. `src-tauri/src/keyword_intent_engine.rs` - 2230 LOC.
4. `src-tauri/src/database/repository.rs` - 2185 LOC.
5. `src-tauri/src/local_model_intent.rs` - 2154 LOC.
6. `src-tauri/src/recommendation_pipeline.rs` - 1617 LOC.
7. `src-tauri/src/application_capability_resolution.rs` - 1047 LOC.
8. `src-tauri/src/evaluation_methodology.rs` - 1040 LOC.
9. `src-tauri/src/recommendation_ranking.rs` - 950 LOC.
10. `src-tauri/src/platform/macos_metadata.rs` - 919 LOC.

## 18. Week 5 To Final Plan Review

No Trello export or detailed planning document was found in the repository. The only planning sources found are `README.md`, `AGENTS.md`, `docs/architecture.md`, and research notes. Therefore the table below is a proposed Week 5-final plan based on current implementation and known planned scope, not a disposition of actual Trello cards.

| Proposed card/theme                                     | Action                         | Rationale                                                                                                                                            |
| ------------------------------------------------------- | ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Week 5 architecture cleanup and documentation alignment | Keep                           | Current implementation needs documented boundaries before more features.                                                                             |
| Separate production from evaluation harnesses           | Keep / simplify                | Move report runners and ignored real-AI smoke out of production source tree; keep deterministic tests.                                               |
| Split dynamic capability discovery module               | Keep                           | Largest production complexity hotspot; do incrementally without behavior changes.                                                                    |
| Legacy closed-set classifier cleanup                    | Keep / simplify                | Preserve thesis history but remove production-compiled dead path when safe.                                                                          |
| Launch/instruction flow                                 | Keep but simplify              | README/architecture still list it, but current launch target persistence is missing. Implement minimal explicit open/instruction only after cleanup. |
| Screen OCR                                              | Postpone or simplify heavily   | Secondary feature; avoid adding screenshot/editor/overlay complexity.                                                                                |
| Windows/Linux parity                                    | Postpone expansion             | Basic adapters already exist. Do not spend Week 5+ on parity beyond bug fixes.                                                                       |
| Online documentation fallback                           | Postpone                       | Optional and network-dependent; not core local MVP.                                                                                                  |
| Evaluation methodology final run                        | Keep                           | Needed for diploma evidence, but do not rerun expensive full real-model benchmark during cleanup.                                                    |
| Week 7 end-to-end scenario                              | Keep in Week 7                 | Do not pull earlier unless cleanup finishes and runtime is stable.                                                                                   |
| UI redesign                                             | Remove/postpone                | Current UI is serviceable. Only hide/collapse diagnostics if needed, no redesign.                                                                    |
| Dependency/library replacement                          | Postpone except tiny utilities | Library swaps can alter behavior; evaluate after cleanup and tests.                                                                                  |
| Database schema rewrite                                 | Remove                         | Do not rewrite migration history. Add only forward migrations for concrete MVP needs.                                                                |

Suggested sequence:

- Week 5: documentation alignment, production/evaluation separation, legacy audit cleanup, module split planning.
- Week 6: minimal launch/instruction path if still required; persist launch target safely; keep no arbitrary shell execution.
- Week 7: end-to-end scenario and focused evaluation; verify query -> candidate -> ranking -> explanation.
- Final weeks: thesis write-up, limitations, screenshots/demo, cleanup only for high-confidence issues.

## 19. Architecture Discrepancies Found

- `docs/architecture.md` has a stale line saying the runtime frontend does not display generated recommendation explanations yet. Current `RecommendationItem.tsx` renders backend-provided explanation reasons.
- `README.md` lists launch/instruction and screen OCR as MVP features, but these are planned/not implemented in the current runtime.
- `application_instructions` and `InstructionPanel` may make instruction flow look implemented, but the current visible recommendation flow does not use them.
- `local_model_intent.rs` comments correctly identify the closed-set classifier as historical/compatibility, but the file is still production-compiled and suppresses dead-code warnings.

## 20. Bottom Line

The codebase is complex because Week 4 added real dynamic capability and hybrid intent infrastructure, not because the architecture is fundamentally broken. The highest-value next step is not a rewrite. It is a careful separation pass: move evaluation/history out of production modules, split the largest mixed files, quarantine unused planned UI/type surfaces, and keep the deterministic recommendation invariants intact.
