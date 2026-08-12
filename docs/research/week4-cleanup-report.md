# Week 4 Cleanup Report

Date: 2026-08-11.

## 1. Motivation

This cleanup separates current MVP runtime code from Week 1-4 research and
evaluation history. It deliberately preserves the implemented recommendation
behavior and does not add features, redesign ranking, change thresholds, or
modify the SQLite schema.

## 2. Baseline From Week 4 Audit

Audit baseline:

- Rust source files under `src-tauri/src`: 30.
- Rust LOC under `src-tauri/src`: about 26,895.
- Frontend source files under `src`: 23.
- Frontend LOC: about 2,577.
- Rust tests: about 268.
- Ignored real-Ollama tests: 4.

Largest baseline hotspots were `capability_discovery.rs`,
`intent_engine_comparison.rs`, `keyword_intent_engine.rs`,
`database/repository.rs`, and `local_model_intent.rs`.

## 3. Changes Performed

- Removed unused legacy frontend surfaces.
- Moved large evaluation/report modules out of `src-tauri/src`.
- Split dynamic capability discovery into focused submodules.
- Renamed the runtime local model module to `local_ai.rs`.
- Moved the legacy closed-set Qwen classifier and benchmark to test/evaluation
  code.
- Moved the ignored real-Ollama dynamic capability smoke to test/evaluation
  code.
- Updated README and architecture wording so launch/OCR/instructions are not
  implied as implemented runtime features.

No dependency, schema, ranking, threshold, prompt, or behavior change was
intentionally introduced.

## 4. Files Removed

Removed because import search showed no runtime callers and no tests depending
on them:

- `src/types/recommendations.ts`
- `src/features/instructions/InstructionPanel.tsx`
- `src/features/screen-analysis/PermissionDialog.tsx`

The SQLite `application_instructions` table and seed data were intentionally
kept.

## 5. Modules Moved

Moved from production source tree to test/evaluation:

- `src-tauri/src/evaluation_methodology.rs` ->
  `src-tauri/tests/evaluation/evaluation_methodology.rs`
- `src-tauri/src/intent_engine_comparison.rs` ->
  `src-tauri/tests/evaluation/intent_engine_comparison.rs`
- `src-tauri/src/intent_evaluation_dataset.rs` ->
  `src-tauri/tests/evaluation/intent_evaluation_dataset.rs`
- ignored dynamic real-Ollama smoke ->
  `src-tauri/tests/evaluation/capability_discovery_real_smoke.rs`
- legacy closed-set Qwen classifier and benchmark ->
  `src-tauri/tests/evaluation/legacy_closed_set_intent.rs`

These remain compiled only for Rust tests through explicit `#[cfg(test)]`
module paths in `src-tauri/src/lib.rs`.

## 6. Modules Split

`src-tauri/src/capability_discovery.rs` became:

- `capability_discovery/mod.rs`: stable re-export surface.
- `analysis.rs`: explicit documentation capability analysis orchestration.
- `canonicalization.rs`: proposal reuse and discovered capability ID creation.
- `constants.rs`: dynamic discovery and semantic retrieval constants.
- `document_text.rs`: bounded local documentation and metadata text handling.
- `embeddings.rs`: embedding cache and vector helpers.
- `error.rs`: discovery error/result type.
- `prompts.rs`: extraction and shortlist prompt/schema/JSON parsing.
- `providers.rs`: Ollama provider trait implementations.
- `semantic_retrieval.rs`: semantic intent retrieval and shortlist routing.
- `types.rs`: request/response/summary DTOs and provider traits.
- `util.rs`: text, slug, and stable hash helpers.
- `tests.rs`: focused deterministic unit tests.

External runtime callers still use `capability_discovery::...` rather than
knowing this internal layout.

## 7. Legacy Classifier Treatment

The historical flow:

```text
query -> Qwen closed-set choice over predefined capability IDs
```

was removed from production compilation. Its prompt/schema, validation,
fallback wrapper, deterministic tests, and ignored benchmark runner now live in
`src-tauri/tests/evaluation/legacy_closed_set_intent.rs`.

Runtime `src-tauri/src/local_ai.rs` now represents optional local Ollama
infrastructure: status, model listing, selected model setting, explicit model
pulls, structured JSON generation, and embeddings.

## 8. Evaluation / Production Separation

Normal runtime source no longer contains the large comparison report generator,
120-query dataset sanity module, methodology fixture orchestration, or the
legacy closed-set benchmark. Evaluation fixtures and historical result files
remain unchanged.

The 120-query dataset remains evaluation/test-only and is still not loaded by
the production recommendation pipeline.

## 9. Dependency Changes

No dependencies were added, removed, or replaced.

## 10. Before / After Project Shape

After cleanup:

- Rust files under `src-tauri/src`: 39, because the large discovery file was
  split into smaller modules.
- Rust LOC under `src-tauri/src`: 22,007.
- Practical production Rust LOC excluding `capability_discovery/tests.rs`:
  21,081.
- Evaluation/test Rust LOC under `src-tauri/tests/evaluation`: 5,107.
- Frontend TS/TSX/JS/MJS LOC: 2,460.
- Frontend TS/TSX/JS/MJS/CSS LOC: 3,382.
- Frontend source files counted as TS/TSX/JS/MJS/CSS: 21.
- Rust `#[test]` count: 267.
- Ignored Rust tests: 4.

Largest remaining production files:

1. `keyword_intent_engine.rs` - 2,230 LOC.
2. `database/repository.rs` - 2,185 LOC.
3. `recommendation_pipeline.rs` - 1,608 LOC.
4. `application_capability_resolution.rs` - 1,047 LOC.
5. `local_ai.rs` - 959 LOC.

## 11. Behavior / Regression Verification

Focused checks run during cleanup:

- `cargo test --manifest-path src-tauri/Cargo.toml --lib intent_evaluation_dataset_matches_seeded_capability_catalog`
- `cargo test --manifest-path src-tauri/Cargo.toml --lib capability_discovery::tests::`
- `cargo test --manifest-path src-tauri/Cargo.toml --lib legacy_closed_set_intent::tests::`
- `cargo test --manifest-path src-tauri/Cargo.toml --lib local_ai::tests::`

Final quality-gate results are recorded in the task completion response.

## 12. Deferred Simplifications

Deferred intentionally:

- shared document text extraction between deterministic evidence resolution and
  dynamic capability discovery;
- shared stable ID/hash helpers;
- centralized evidence-method enum/constants;
- repository split;
- Keyword Engine split;
- dependency replacements.

The first three touch serialized values, evidence text, ranking labels, or
stable IDs, so they should be done only with dedicated before/after fixture
tests.

## 13. Risks / Limitations

- `database/repository.rs` and `keyword_intent_engine.rs` remain large.
- `recommendation_pipeline.rs` still contains extensive co-located tests.
- Documentation text helpers are still duplicated to avoid changing extraction
  output or hashes.
- Evaluation modules still need private crate access, so they are test-only
  path modules rather than ordinary black-box integration tests.

## 14. Why A Rewrite Was Rejected

The audit showed a working architecture with clear boundaries, not a broken
system. A rewrite would risk changing recommendation semantics, thresholds,
ranking weights, and persisted-data behavior. The cleanup therefore preserved
runtime behavior and reduced complexity by moving history/evaluation out of
production and splitting the largest mixed module.

## 15. Impact On Week 5 Development

Week 5 can start from a smaller production source tree with clearer local AI
and dynamic capability boundaries. The next work can focus on remaining MVP
product behavior instead of rediscovering Week 4 experimental history.

## Important Boundaries Kept

These remain intentionally:

- Keyword Engine: deterministic measured fast path and baseline.
- Candidate Resolver: evidence-backed local eligibility boundary.
- Ranking Engine: deterministic scoring boundary.
- Explanation Generator: deterministic reason generation.
- Dynamic capability catalog: needed for documentation-backed discovered
  capabilities.
- SQLite persistence: local cache/source of truth.
- PlatformAdapter: OS boundary.
- Windows/Linux basic adapters: explicit reduced-scope support.
- explicit `unknownIntent`, `noCandidates`, and `semanticUnavailable` states.
- evaluation datasets and historical research reports.

Their existence is not cleanup failure; they are justified architecture.

## Library Decisions After Cleanup

- Ollama client: keep custom. Current provider is small and tailored.
- Hashing: keep custom for now. Reconsider only with stable-ID migration tests.
- HTML parsing: keep custom stripper for now. Reconsider `html2text` later with
  extraction fixture comparisons.
- Timestamp parsing: keep custom for now; `time` may be useful later.
- Linux desktop parsing: keep custom because Linux scope is basic.
- SQLite abstraction: keep `rusqlite`; no ORM.
- Vector similarity: keep custom JSON vectors/dot product; catalog is small.
