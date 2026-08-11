# Local Tool Recommender Architecture

This document describes the current repository architecture and the planned MVP
architecture. It is intended to be useful for future implementation tasks and as
a technical source for the thesis architecture section.

The most important distinction in this document is:

- Current / implemented: present in the repository today.
- Planned for MVP: architectural direction, not implemented yet.

The current visible `CommandPalette` connects the main natural-language
recommendation input to the real backend recommendation pipeline while keeping a
separate compact diagnostic device-analysis panel. The diagnostic panel uses
real persisted detected application data for scanner/sync/evidence
verification, and its filter remains a detected-application filter rather than
an intent search box.

## 1. Architecture Overview

The project is a local-first desktop application that recommends local or system
tools for a natural-language task. The MVP architecture separates UI concerns,
native system access, persistence, capability discovery, and recommendation
logic.

Current implemented foundation:

```text
React + TypeScript + Vite
        |
        v
Tauri IPC
        |
        v
Rust backend
        |
        v
Repository layer
        |
        v
SQLite
```

Target MVP pipeline:

```text
                         LOCAL DEVICE
                              |
                  +-----------+-----------+
                  |                       |
           Platform Adapter       Application Scanner
                  |                       |
                  +-----------+-----------+
                              |
                              v
                   Detected Applications
                              |
                              v
                    Metadata Collectors
                              |
                              v
                Documentation Collectors
                              |
                              v
                    Capability Evidence
                              |
                              v
                           SQLite
                              |
                              |
User Query -> Normalization   |
                |             |
                v             |
   Local Model Intent Engine  |
                |             |
                v             |
        Keyword Fallback      |
                |             |
                v             |
            Capability -------+
                |
                v
        Candidate Resolver
                |
                v
     Deterministic Ranking
                |
                v
      Explanation Generator
                |
                v
 Explainable Recommendations
                |
                v
       Launch / Instruction
```

Current status of that target:

- Implemented: React command-palette UI shell, Tauri IPC, Rust commands, shared
  platform adapter abstraction, bounded macOS application scanning,
  basic Windows registry application discovery, basic Linux `.desktop`
  application discovery,
  deterministic application matching against the curated catalog, detected
  application sync into SQLite, SQLite initialization, migrations, repository
  layer, metadata/documentation/evidence persistence schema, macOS local
  metadata/documentation collection, deterministic capability evidence
  resolution, candidate resolution, deterministic ranking, deterministic
  recommendation explanation generation, SQLite-backed scan caching, Ollama
  local-model intent provider integration with keyword fallback, selected-model
  persistence, and seed catalog data.
- Planned: system-tool discovery, richer alias data if needed, Windows/Linux
  metadata collectors, local-model evidence inference, application launching,
  and optional screen OCR.

## 2. Frontend / Backend Boundary

The intended boundary is:

```text
React
  |
  v
Frontend service layer
  |
  v
Tauri IPC
  |
  v
Rust commands
  |
  v
Rust services / repositories
  |
  v
SQLite or platform APIs
```

Current implementation:

- React calls Tauri through `src/services/tauri.ts`.
- Frontend IPC response types live in `src/types/ipc.ts`, and the visible
  recommendation results UI consumes the backend pipeline result types directly.
- The optional Local AI setup/status strip also uses typed IPC. It reads
  backend provider state, can select an already-installed evaluated model, and
  can explicitly start an Ollama model pull. It does not perform HTTP calls to
  Ollama directly from React.
- Tauri commands live in `src-tauri/src/commands/mod.rs`.
- Database access is encapsulated in `src-tauri/src/database`.
- Device-analysis scan/cache orchestration lives in
  `src-tauri/src/device_analysis.rs`.

Boundary rules:

- React must not access SQLite directly.
- React must not execute OS-specific scanning logic.
- Filesystem access, system integration, application scanning, launching,
  permissions, and SQLite persistence belong in Rust.
- Tauri command handlers should stay small.
- Non-trivial backend logic belongs in Rust modules, services, or repositories.
- Structured data should cross the IPC boundary.

Current visible recommendation flow:

```text
CommandPalette task input
  |
  v
src/services/tauri.ts getRecommendationsForQuery
  |
  v
Tauri IPC get_recommendations_for_query
  |
  v
Recommendation Pipeline
  |
  v
Explained ranked recommendations
  |
  v
CommandPalette results UI
```

The Device Analysis panel remains a secondary diagnostic surface below the
primary recommendation results. It does not submit natural-language intent
queries and does not rank applications.

## 3. Platform Adapter Architecture

Platform-specific behavior should be isolated behind platform interfaces:

```text
Domain / Application Logic
        |
        v
Platform Interface
        |
        v
+---------------+-----------------+---------------+
| macOS Adapter | Windows Adapter | Linux Adapter |
+---------------+-----------------+---------------+
```

Planned responsibilities:

- OS information.
- Application discovery.
- Application launching.
- Metadata collection.
- Local documentation discovery where supported.
- Screen capture.
- Permission checks.
- OS-specific system tools.

Current implementation:

- `src-tauri/src/platform` defines the shared `PlatformAdapter` trait, platform
  result/error types, OS information, discovery result records, launch targets,
  and permission identifiers/statuses.
- `macos`, `windows`, and `linux` modules provide minimal adapter structs that
  conform to the shared trait.
- A single resolver, `current_platform_adapter`, chooses the current adapter
  using conditional compilation inside the platform module.
- `get_os_info` now reads basic platform and architecture through the current
  adapter.
- The macOS adapter performs bounded discovery of `.app` bundles from standard
  system-wide, system, utility, and user application directories.
- The Windows adapter performs basic installed application discovery from the
  standard machine-wide 64-bit, machine-wide 32-bit, and current-user uninstall
  registry locations. It reads registry values through native Win32 registry
  APIs and does not treat uninstall commands as launch commands.
- The Linux adapter performs basic installed application discovery by scanning
  standard `.desktop` entry locations.
- System-tool discovery, launching, and real permission checks are
  contract/stub-level only.

MVP direction:

- macOS is the primary full implementation target.
- Windows and Ubuntu need basic adapters during the MVP, with shared domain
  logic and explicit unsupported results where full behavior is not available.

## 4. Application Scanning Pipeline

Planned scan flow:

```text
Platform Adapter
      |
      v
Application Scanner
      |
      v
Raw detected applications
      |
      v
Application normalization
      |
      v
DetectedApplication domain objects
      |
      v
Repository
      |
      v
detected_applications
```

The scanner output represents applications actually found on the current
device. A detected application may match a known catalog application, but
unknown detected applications should still be stored and represented.

Current implementation:

- The `detected_applications` table exists.
- macOS application scanning is implemented behind `PlatformAdapter` and returns
  platform-independent discovered application records.
- Windows application scanning reads uninstall registry entries that have a
  display name and are not marked as system components. It stores version and
  install location when available, but returns an unsupported launch target
  because the uninstall registry is not a safe launcher source.
- Linux application scanning reads standard `.desktop` files, respects
  `Type`, `Hidden`, `NoDisplay`, and `TryExec`, and returns a desktop-entry
  launch reference rather than a shell command.
- Application discovery reports recoverable scan warning counts for inaccessible
  optional locations, skipped entries, malformed entries, unavailable metadata,
  and stale paths. These warnings are returned with fresh diagnostics for the
  current run, not stored as scan history.
- Deterministic matching compares discovered applications against curated
  catalog records loaded from SQLite. Matching prefers stable catalog
  identifiers when both sides provide one, then uses conservative exact
  normalized-name fallback.
- `ensure_device_analysis` reads cached persisted analysis from SQLite when the
  cache is fresh, or runs the full scan pipeline when the cache is missing,
  stale, or produced by an old scanner version.
- `force_device_analysis_rescan` is the explicit manual refresh path. It always
  runs the full scan pipeline.
- `get_detected_applications` reads the latest persisted detected application
  state for the current platform without scanning.
- Seed data does not populate `detected_applications`.

### Scan cache policy

SQLite is the persistent scan cache. There is no separate in-memory cache layer.

The `scan_state` table stores one latest successful scan marker per platform:

- `platform`
- `last_successful_scan_at`
- `scanner_version`

The current cache version is `SCAN_CACHE_VERSION = 1`. The default refresh
interval is 24 hours. A full scan is required only when:

- there is no `scan_state` row for the current platform;
- the previous successful scan is at least 24 hours old;
- the stored scanner version differs from the current scanner version;
- the user explicitly requests Rescan.

The `last_successful_scan_at` value is written only after scanning, matching,
detected application persistence, local metadata/documentation collection, and
capability-evidence resolution all succeed. The pipeline runs inside a
transaction after application discovery has completed. If an automatic refresh
fails while an older cache exists, the previous SQLite cache is preserved and
the diagnostics response includes the refresh error.

Recoverable scanner issues do not make a full scan fail when usable
applications remain available. Fatal platform errors, including unsupported
platform discovery, stop the refresh and do not update `last_successful_scan_at`.

A successful full rescan represents the current device snapshot for the
platform: detected applications missing from the latest scanner output are
pruned, and collected metadata, documentation sources, and capability evidence
for that platform are regenerated.

## 5. Curated Applications vs Detected Applications

These two concepts must stay separate.

### `applications`

`applications` is the curated/reference catalog of known applications. It can
contain applications that are not installed on the current device.

Examples from current seed data:

- Preview.
- HandBrake.
- FFmpeg.
- Snipping Tool.
- Tesseract.

A row in `applications` is not proof that the program is installed.

### `detected_applications`

`detected_applications` represents applications actually discovered on the
current device by a future scanner.

Conceptual relationship:

```text
applications
     ^
     | optional match
detected_applications
```

A detected application may reference a curated application through the nullable
`application_id` field. Unknown detected applications should be representable by
leaving that field empty.

## 6. Metadata and Documentation Discovery

Planned local-first discovery flow:

```text
Detected Application
        |
        v
Metadata Collector
        |
        v
Local Documentation Collector
        |
        v
Structured Evidence
```

For macOS, planned metadata/documentation sources include:

- `Info.plist`.
- Bundle identifier.
- Version.
- Supported document/content types.
- Export types where available.
- URL schemes.
- macOS Services declarations.
- Local Help Book or other local documentation.

Metadata is evidence, not automatic proof of a capability. For example:

```text
Application supports PDF files
```

does not automatically prove:

```text
pdf.merge
```

Official online documentation may later be used as a fallback, but the primary
discovery flow should remain local-first.

Current implementation:

- A macOS local metadata collector reads selected `Info.plist` fields from
  detected `.app` bundles.
- The macOS collector persists selected identity evidence, document/content type
  declarations, imported/exported type declarations, and URL scheme declarations
  as `application_metadata`, plus selected macOS Services declarations where
  available.
- A bounded macOS documentation collector records Help Book references and
  obvious local documentation resources from application bundles as
  `documentation_sources`.
- The collector is connected after detected applications are matched and
  persisted through the shared device-analysis pipeline.
- Windows/Linux metadata and documentation collectors are not implemented.
- `application_metadata` stores key/value metadata for a concrete
  `detected_applications` row.
- `documentation_sources` stores deterministic documentation references for a
  concrete `detected_applications` row.
- Capability inference, crawling, downloading, and documentation content
  extraction are not implemented.

## 7. Capability Evidence Model

Evidence-based capability discovery is planned so the application can explain
why a detected tool is considered useful for a capability.

A detected application's capability may be supported by:

1. Curated `application_capabilities`.
2. Metadata.
3. Local documentation.
4. Deterministic inference rules.
5. Lightweight local-model inference where appropriate.

Evidence should preserve:

- Application or detected application reference.
- Capability.
- Source.
- Source reference.
- Confidence.
- Inference method.
- Short evidence or explanation.

The lightweight local model must not invent capabilities from an application
name without supporting evidence. It may help classify or interpret collected
evidence, but it should not become the source of truth.

Current implementation:

- Curated application-capability mappings exist in `application_capabilities`.
- `capability_evidence` exists for evidence tied to a concrete detected
  application and an existing capability.
- A deterministic capability resolver creates `capability_evidence` for real
  detected applications from matched curated mappings.
- The resolver can also create evidence from conservative metadata rules over
  explicit `NSServices` operation text and from explicit local documentation
  phrases found in bounded local text/HTML sources.
- Broad document/content type support alone does not create operation
  capability evidence.
- Application names alone do not create capability evidence.
- Confidence values are fixed by evidence type: curated mappings reuse the
  curated mapping confidence, metadata rules use `0.80`, and documentation rules
  use `0.85`.
- Local-model evidence extraction is not implemented.

## 8. Intent Detection Architecture

Implemented hybrid MVP flow:

```text
Natural-language query
        |
        v
Normalization
        |
        v
Local Model Intent Engine
        |
        v
Validated capability result
        |
        v
Keyword Intent Engine fallback
        |
        v
Supported capability
```

The keyword/rule engine remains:

- Baseline.
- Deterministic fallback.
- Evaluation comparison.
- Recovery path if the local model fails or times out.

The lightweight local model is used for:

- Ukrainian and English query understanding.
- Intent classification.
- Semantic matching to the fixed capability set.

The local model must only return supported capability IDs. It must not:

- Create arbitrary capabilities.
- Launch applications.
- Execute commands.
- Be treated as the source of truth for OS/application functionality.
- Receive detected applications, local paths, metadata, candidate lists,
  evidence rows, ranking scores, launch targets, or other device-analysis data.

Current implementation:

- Query normalization is implemented in Rust as a standalone domain module.
- Normalization preserves the original query and returns a structured result
  with normalized text, detected language, and normalized tokens.
- Unicode normalization uses standalone ICU4X `icu_normalizer` with NFKC before
  project-specific cleanup.
- Language detection uses `whatlang` locally with an English/Ukrainian
  allowlist and returns `unknown` for short or unsupported inputs.
- English word-form normalization uses `rust-stemmers` Snowball stemming on
  normalized token output.
- Ukrainian token forms are preserved after Unicode/text normalization because
  no lightweight mature Rust Ukrainian morphology dependency is currently used.
- Keyword intent classification is implemented in Rust as a deterministic
  baseline module.
- The keyword engine consumes `NormalizedQuery`; raw user strings should pass
  through query normalization before classification.
- Engine construction validates the supported capability catalog and refuses
  rules or examples that reference capability IDs outside the seeded
  `capabilities` table.
- Runtime/reference knowledge comes from explicit English/Ukrainian keyword
  rules and seeded SQLite `capability_examples`, which the repository can list
  for engine assembly.
- Scoring is deterministic rule strength, not a calibrated probability. Exact
  seeded-example matches, phrase rules, token-set rules, and conservative
  seeded-example overlap add fixed weights, capped at `0.99`.
- The classifier returns method `keyword`, primary capability ID when the score
  reaches the current `0.55` threshold, up to three alternatives above `0.40`,
  and match details for debugging/explanation. Below threshold it returns an
  explicit unknown state.
- The keyword engine does not use a local model, embeddings, vector search,
  fuzzy matching, cloud APIs, or runtime evaluation data.
- `src-tauri/src/local_model_intent.rs` implements the local-model intent
  boundary. It defines `LocalModelProvider`, the Ollama-backed provider,
  evaluated compatible model metadata, selected-model runtime status, structured
  result validation, keyword fallback orchestration, and an ignored explicit
  benchmark runner.
- `OllamaProvider` is the first implemented provider. Ollama-specific endpoint
  handling, local model listing, model pull, generation request/response
  parsing, and running-model/memory benchmark access stay inside the provider
  layer.
- Future local runtimes should fit behind the same provider concept:

```text
LocalModelProvider
├── OllamaProvider        implemented
└── ManagedGgufProvider   planned, not implemented
```

- The future `ManagedGgufProvider` may support app-managed GGUF artifacts,
  direct model downloads, and llama.cpp/local runtime execution. This is not
  implemented in the current card.
- Ollama availability is detected from the backend through the local HTTP API,
  not by assuming that the CLI exists. Provider contact failures are represented
  as normal unavailable runtime state.
- Runtime status is exposed as `LocalModelRuntimeStatus` with provider,
  availability, local models, selected model, readiness, version, evaluated
  models, recommended model, and optional error text.
- The centralized evaluated model list currently includes `qwen3:0.6b`,
  `qwen3:1.7b`, `gemma3:1b`, and `gemma3:270m`. Production local-model intent
  classification only uses evaluated compatible models.
- Benchmarking on 2026-08-11 selected `qwen3:1.7b` as the recommended Ollama
  model because it had the strongest measured Ukrainian, English, and overall
  accuracy on the 120-query bilingual dataset. The benchmark report lives at
  `docs/research/local-intent-model-evaluation.md`.
- Model setup is optional and non-blocking. Application startup does not install
  Ollama, pull a model, block on AI setup, or prevent keyword intent matching.
- If Ollama is unavailable, no evaluated model is installed, the selected model
  is missing, a request times out, the provider fails, the model returns
  malformed output, the primary capability ID is invalid, or a non-null model
  match is below the local-model acceptance threshold, the hybrid intent engine
  falls back to the Keyword Intent Engine.
- A valid model `null` capability result is an explicit local-model unknown
  intent, not an error, and does not invent a capability.
- Intent provenance is preserved through `method`: `keyword` for the baseline,
  `localModel` for accepted model classifications, and `keywordFallback` when
  the hybrid engine falls back to keyword classification.
- Local-model confidence is an uncalibrated model-reported match strength. It
  must not be presented as a statistical probability. Non-null local-model
  matches are accepted only when their rounded match strength is at least the
  same `0.55` threshold used by the keyword engine for known-intent decisions;
  weaker non-null model guesses fall back to the keyword engine so they do not
  enter candidate resolution.
- The selected local model is persisted in SQLite application settings under
  `local_model.selected_model`. A missing persisted model falls back to keyword
  behavior and is surfaced in local-model runtime status; it is not pulled
  automatically.
- Explicit model downloads use the provider-backed Ollama pull API after user
  action. The app does not run `ollama pull` as an arbitrary shell command,
  execute installation scripts, request sudo/admin privileges, or silently
  install Ollama.
- The intent evaluation dataset in `evaluation/intent-dataset/queries.json` is
  test-only coverage data. It is loaded only by Rust tests and is not a runtime
  knowledge source.
- A backend application-level recommendation pipeline translates a raw user
  query into either explained ranked recommendations, an unknown-intent result,
  or a known-intent/no-local-candidates result. The visible `CommandPalette`
  submits its primary natural-language input to this pipeline through the typed
  frontend service layer.

## 9. Candidate Resolution, Deterministic Ranking, and Explanations

Planned recommendation flow:

```text
Capability
    +
Detected applications
    +
Capability evidence
        |
        v
Candidate Resolver
        |
        v
Deterministic Ranking
```

Potential ranking factors:

- Required capability match.
- Evidence confidence.
- Actually detected/installed.
- Local availability.
- System/official tool.
- Free.
- Requires Internet.
- Usability or ease of use where known.

The final ranking should remain deterministic in the MVP. The local LLM should
not directly determine the final recommendation order.

Current implementation:

- Candidate resolution is implemented in Rust as a deterministic domain module.
- Input is an already-known capability ID plus the current platform. The
  resolver does not depend on a specific intent source, so the keyword baseline
  and local model intent engine can feed it the same validated capability ID.
- Capability IDs are validated against the SQLite `capabilities` table. Unknown
  IDs return an explicit unknown-capability error and do not create dynamic
  capabilities.
- Eligibility is based on persisted `capability_evidence` joined to real
  `detected_applications` for the current platform. Curated
  `application_capabilities` are not joined directly during candidate
  resolution; they matter only after the capability resolver has materialized
  them into evidence for detected applications.
- A candidate may be catalog-matched or unmatched. Catalog data enriches a
  candidate when present, but a detected unmatched application with persisted
  evidence for the requested capability is still eligible.
- Multiple evidence rows for the same detected application and capability are
  grouped into one logical candidate. Evidence is preserved, and
  `strongest_evidence` is selected deterministically by highest evidence
  confidence, then stable evidence metadata ties.
- Candidate output carries detected application identity, optional catalog
  application data, the requested capability, supporting evidence,
  strongest evidence, system-tool status, and launch availability.
- System-tool status is derived only from the matched catalog application's
  `is_system` field. Unmatched applications are not guessed to be system tools.
- Launch target kind is not currently persisted, so candidates expose launch
  availability as `unknown` with reason `launch_target_not_persisted`.
- If the capability exists but no detected application has persisted evidence
  for it, the resolver returns an empty list. This is the future no-candidate
  state, not an error.
- Candidate ordering is stable by detected application ID and is not
  recommendation ranking.
- The resolver does not infer capabilities, fuzzy-match application names, call
  an LLM, use embeddings, search the web, launch tools, or install software.
- Deterministic ranking is implemented in Rust as a separate domain module that
  consumes `RecommendationCandidate` values from the Candidate Resolver. It does
  not query arbitrary applications again and is independent from keyword or
  local-model intent detection.
- Ranked output is `RankedRecommendation`: the preserved candidate, a
  deterministic `ranking_score`, and structured `RankingFactor` rows with
  factor kind, value, contribution, and source for later explanation.
- Ranking returns at most three recommendations. It returns `[]` for zero
  candidates, one row for one candidate, two rows for two candidates, and the top
  three for larger candidate sets. It never pads with fabricated alternatives.
- The score is a deterministic 0-100 ranking utility, not a probability. Current
  weights are centralized as:
  `strongest_evidence = 70`, `evidence_method_quality = 10`,
  `corroborating_evidence = 5`, `system_tool = 8`, `catalog_free = 4`, and
  `catalog_local = 3`.
- Scoring formula:
  `score = strongest_evidence.confidence * 70 + method_quality * 10 + bounded_corroboration + system_bonus + catalog_free_bonus + catalog_local_bonus`.
  Method quality is currently `curated = 1.0`, `documentation_rule = 0.85`,
  `metadata_rule = 0.80`, and unknown/future methods are neutral until their
  semantics are documented.
- Evidence aggregation uses the candidate's strongest evidence as the primary
  relevance signal. Additional independent evidence records add a bounded
  corroboration bonus of `2.5` points each, capped at two independent records
  and five points total. Independence is based on
  `(inference_method, source_type, source_reference)`, so duplicate evidence
  cannot inflate ranking without bound.
- Supported ranking criteria from current data: task/capability relevance from
  `capability_evidence.confidence`, evidence method quality from implemented
  inference methods, system/native status from matched catalog `is_system`,
  free status from matched catalog `is_free`, and local application status from
  matched catalog `is_local`.
- Eligibility-only or unavailable criteria: installed/detected status is an
  eligibility condition guaranteed by the Candidate Resolver and contributes
  `0`; launch availability is currently unknown because launch target kind is
  not persisted; ease of use has no persisted field; required-format support has
  no structured ranking input; requires-Internet/offline operation is not
  inferred from application names or local installation.
- Unmatched candidates with evidence remain eligible but receive neutral
  catalog-backed free/local/system factors because the catalog fields are
  unknown for them.
- Tie-breaking is deterministic after score comparison: strongest evidence
  confidence, strongest evidence method quality, normalized detected application
  name, then detected application ID.
- Ranking preserves candidate/evidence facts. It does not invent evidence,
  alter confidence, change detected/catalog status, infer capabilities,
  fuzzy-match names, call an LLM, use embeddings, search the web, launch tools,
  or install software.
- Recommendation explanation generation is implemented as a separate
  deterministic backend/domain module after ranking. It consumes the
  `RankedRecommendation`, its structured ranking factors, and the candidate's
  strongest persisted evidence.
- Pipeline recommendation output is `ExplainedRecommendation`: the preserved
  candidate, ranking score, ranking factors, and a `RecommendationExplanation`
  with generated language plus ordered structured reason rows.
- Explanation reason kinds currently cover capability evidence, evidence
  source/provenance, corroborating evidence, system-tool status, catalog free
  status, and catalog local status.
- Capability and evidence-source reasons are derived from the candidate's
  strongest `capability_evidence` row. Secondary reasons are emitted only when
  the Ranking Engine produced a positive corresponding factor contribution.
- Explanation text is produced from deterministic English/Ukrainian templates.
  Ukrainian is used for detected Ukrainian queries. English is used for
  detected English queries and for `unknown` language queries.
- The explanation layer does not change intent detection, candidate
  eligibility, ranking score, or ranking order. It does not call an LLM, use
  randomness, translate externally, search the web, infer offline status,
  infer ease of use, infer format support, or describe the ranking score as a
  probability.
- Runtime UI does not display recommendation fixtures.
- Runtime UI exposes a separate diagnostic filter for already-loaded persisted
  detected applications; that filter is not an intent or recommendation flow.
- Repository tests still verify the seeded application-capability mappings using
  deterministic in-memory data.

## 10. End-to-End Recommendation Pipeline

Current implemented backend flow:

```text
Natural Query
      |
      v
Query Normalization
      |
      v
Local Model Intent Engine
      |
      v
Keyword fallback when needed
      |
      v
Candidate Resolver
      |
      v
Ranking Engine
      |
      v
Explanation Generator
      |
      v
RecommendationPipelineResult
```

Current implementation:

- `src-tauri/src/recommendation_pipeline.rs` is the application-level
  orchestration boundary. It coordinates existing modules and does not
  reimplement normalization, keyword rules, candidate eligibility, or ranking.
- Input is the raw natural-language query plus the current platform selected by
  the platform adapter at the Tauri command boundary. The frontend does not
  normalize or classify queries before calling the pipeline.
- The active intent stage is the hybrid local-model-with-keyword-fallback
  engine. The pipeline builds the keyword baseline from the SQLite
  `capabilities` table and seeded `capability_examples`, reads local model
  runtime status from the provider boundary, and attempts the selected
  evaluated local model before falling back to keyword classification when the
  model path is unavailable or invalid.
- The production pipeline does not load
  `evaluation/intent-dataset/queries.json`; that dataset remains test/evaluation
  data only.
- The pipeline boundary is intentionally independent from a specific provider.
  Ollama HTTP calls live in `OllamaProvider`; the Candidate Resolver, Ranking
  Engine, and Explanation Generator consume only validated capability IDs and do
  not know which intent provider produced them.
- Output is `RecommendationPipelineResult`, containing the original query,
  normalized query text, detected query language, normalized tokens, full
  `IntentClassification`, status, candidate count, and explained ranked
  recommendations.
- Result status values are explicit:
  `recommendations`, `unknownIntent`, and `noCandidates`.
- `recommendations` means intent matched a supported capability, local
  candidates were resolved from persisted detected-app evidence, and ranking
  returned one to three `ExplainedRecommendation` values with structured
  explanation reasons.
- `unknownIntent` is a normal non-error outcome. The Candidate Resolver and
  Ranking Engine are not called, no capability is invented, and normalization
  plus intent metadata are still returned.
- `noCandidates` is a normal non-error outcome. The capability is preserved, but
  the Candidate Resolver found no detected local applications with persisted
  supporting evidence. The pipeline does not return curated-only applications,
  search the web, or fabricate recommendations.
- Infrastructure/domain failures still use structured IPC errors through the
  existing command error model. Unknown intent and no candidates are not thrown
  as application exceptions.
- `get_recommendations_for_query` is the typed read-only Tauri command for the
  complete flow. It does not expose internal database operations, launch tools,
  search the web, install software, store query history, or learn user
  preferences. Local model inference, when ready, is limited to the local
  Ollama provider and intent classification only.
- `src/services/tauri.ts` exposes a typed `getRecommendationsForQuery` wrapper,
  and `src/types/ipc.ts` contains the corresponding TypeScript result models.
- The visible `CommandPalette` displays the full pipeline result states:
  loading, recommendations, unknown intent, no candidates, and infrastructure
  errors. Backend-generated explanation reasons are rendered directly; React
  does not generate recommendation prose.

## 11. Explainable Recommendations

Every recommendation should contain more than a numeric score.

Conceptual shape:

```text
Recommendation
- application
- capability
- score
- explanation
- availability/status information
```

Example current structured reasons:

```text
- Confirmed support for screen recording
- Confirmed by the application capability catalog
- Built-in system application
```

Current implementation:

- Runtime frontend does not display generated recommendation explanations yet.
- Ranked backend results preserve structured factor contributions for
  explanation generation.
- `src-tauri/src/recommendation_explanation.rs` turns ranked recommendation
  facts into deterministic `RecommendationExplanation` records. Each reason has
  a reason kind, short user-facing text, and a source field pointing to the
  ranking factor or strongest evidence field it came from.
- The generator explains capability relevance from persisted strongest evidence
  and explains evidence provenance based on `curated`, `documentation_rule`, or
  `metadata_rule` inference methods.
- System, free, local, and corroborating-evidence reasons are emitted only when
  the corresponding ranking factor has a positive contribution. Zero-weight or
  unknown factors such as launch availability, ease of use, required format
  support, installed eligibility, and offline/Internet behavior do not produce
  user-facing reasons.
- Explanations use deterministic English and Ukrainian templates. Unknown
  query language defaults to English output.
- Seeded `application_instructions` remain available for the future
  recommendation flow.
- Backend catalog records are not treated as installed applications.

## 12. Screen Capture / OCR Optional Context

Screen context is separate from the main recommendation pipeline.

Planned flow:

```text
Explicit user action
        |
        v
Single screenshot
        |
        v
Local OCR
        |
        v
Extracted text
        |
        v
Additional intent context
```

Constraints:

- Explicit user action only.
- Permission must be checked.
- Capture one screenshot.
- OCR should run locally.
- No continuous screen monitoring.
- No automatic UI interaction.
- Screenshot editor and overlay are outside MVP.
- Temporary screenshot data should not be permanently stored unless explicitly
  required.

Current implementation:

- The reusable `PermissionDialog` component exists.
- Real screen capture and OCR are not implemented.

## 13. Privacy Boundaries

MVP privacy principles:

- Local-first processing.
- No mandatory cloud LLM.
- No background screen monitoring.
- No hidden keyboard/input collection.
- No default user query history.
- No feedback-history storage.
- No autonomous execution.
- Application launching happens only after explicit user action.
- Arbitrary user or model text must never be executed as shell commands.

Current implementation:

- No query-history table exists.
- No feedback table exists.
- No application launcher exists.
- No screen capture/OCR pipeline exists.

## 14. Current SQLite Tables

The current schema is defined in `src-tauri/src/database/schema.rs` with schema
version `7`.

### `schema_migrations`

Columns:

- `version INTEGER PRIMARY KEY`
- `applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP`

Responsibility:

- Tracks applied schema versions.

### `capabilities`

Columns:

- `id TEXT PRIMARY KEY`
- `name TEXT NOT NULL`
- `description TEXT NOT NULL`

Responsibility:

- Stores supported platform-independent capabilities.

### `applications`

Columns:

- `id TEXT PRIMARY KEY`
- `identifier TEXT`
- `name TEXT NOT NULL`
- `platform TEXT NOT NULL`
- `is_system INTEGER NOT NULL CHECK (is_system IN (0, 1))`
- `is_free INTEGER NOT NULL CHECK (is_free IN (0, 1))`
- `is_local INTEGER NOT NULL CHECK (is_local IN (0, 1))`

Responsibility:

- Stores the curated/reference catalog of known system and third-party tools.
- Stores an optional stable platform identifier when the catalog has one.
- Does not prove that an application is installed on the current device.

### `application_capabilities`

Columns:

- `application_id TEXT NOT NULL`
- `capability_id TEXT NOT NULL`
- `confidence REAL NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0)`

Constraints:

- Primary key: `(application_id, capability_id)`.
- Foreign key: `application_id` references `applications(id)` with cascade
  delete.
- Foreign key: `capability_id` references `capabilities(id)` with cascade
  delete.

Responsibility:

- Stores curated application-to-capability mappings with static confidence.

### `detected_applications`

Columns:

- `id TEXT PRIMARY KEY`
- `application_id TEXT`
- `identifier TEXT`
- `match_method TEXT NOT NULL DEFAULT 'unmatched'`
- `name TEXT NOT NULL`
- `path TEXT NOT NULL`
- `version TEXT`
- `platform TEXT NOT NULL`
- `detected_at TEXT NOT NULL`

Constraints:

- Foreign key: `application_id` references `applications(id)` with set-null on
  delete.
- Check: `match_method` is one of `identifier`, `normalizedName`, `ambiguous`,
  or `unmatched`.

Responsibility:

- Reserved for applications actually found on the current device.
- Uses a deterministic primary key generated from platform plus bundle/package
  identifier when available, otherwise platform plus path.
- Stores a catalog reference only when deterministic matching produced an
  unambiguous `identifier` or `normalizedName` match.
- Stores `ambiguous` and `unmatched` states without a catalog reference.
- Must not be populated by fake catalog seed data.

### `application_metadata`

Columns:

- `id TEXT PRIMARY KEY`
- `detected_application_id TEXT NOT NULL`
- `source_type TEXT NOT NULL`
- `metadata_key TEXT NOT NULL`
- `metadata_value TEXT NOT NULL`
- `collected_at TEXT NOT NULL`

Constraints and indexes:

- Unique: `(detected_application_id, source_type, metadata_key)`.
- Foreign key: `detected_application_id` references
  `detected_applications(id)` with cascade delete.
- Index: `idx_application_metadata_detected_application_id`.

Responsibility:

- Stores structured metadata collected for a concrete detected application.
- Uses generic key/value records so new metadata fields do not require new
  columns.

### `documentation_sources`

Columns:

- `id TEXT PRIMARY KEY`
- `detected_application_id TEXT NOT NULL`
- `source_type TEXT NOT NULL`
- `source_reference TEXT NOT NULL`
- `title TEXT`
- `collected_at TEXT NOT NULL`

Constraints and indexes:

- Unique: `(detected_application_id, source_type, source_reference)`.
- Foreign key: `detected_application_id` references
  `detected_applications(id)` with cascade delete.
- Index: `idx_documentation_sources_detected_application_id`.

Responsibility:

- Stores references to local or deterministically discovered documentation
  sources for a concrete detected application.
- Does not store crawled/downloaded documentation content.

### `capability_evidence`

Columns:

- `id TEXT PRIMARY KEY`
- `detected_application_id TEXT NOT NULL`
- `capability_id TEXT NOT NULL`
- `source_type TEXT NOT NULL`
- `source_reference TEXT NOT NULL`
- `evidence_text TEXT NOT NULL`
- `confidence REAL NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0)`
- `inference_method TEXT NOT NULL`
- `collected_at TEXT NOT NULL`

Constraints and indexes:

- Unique:
  `(detected_application_id, capability_id, source_type, source_reference, inference_method)`.
- Foreign key: `detected_application_id` references
  `detected_applications(id)` with cascade delete.
- Foreign key: `capability_id` references `capabilities(id)` with cascade
  delete.
- Index: `idx_capability_evidence_detected_application_id`.
- Index: `idx_capability_evidence_capability_id`.

Responsibility:

- Stores short evidence that a concrete detected application supports an
  existing capability.
- Supports future capability inference without implementing inference in the
  current code.

### `capability_examples`

Columns:

- `id TEXT PRIMARY KEY`
- `capability_id TEXT NOT NULL`
- `text TEXT NOT NULL`
- `language TEXT NOT NULL`

Constraints:

- Unique: `(capability_id, text, language)`.
- Foreign key: `capability_id` references `capabilities(id)` with cascade
  delete.

Responsibility:

- Stores English and Ukrainian example queries for supported capabilities.
- These examples are not user query history.

### `application_instructions`

Columns:

- `id TEXT PRIMARY KEY`
- `application_id TEXT NOT NULL`
- `capability_id TEXT NOT NULL`
- `language TEXT NOT NULL`
- `content TEXT NOT NULL`

Constraints:

- Unique: `(application_id, capability_id, language)`.
- Foreign key: `application_id` references `applications(id)` with cascade
  delete.
- Foreign key: `capability_id` references `capabilities(id)` with cascade
  delete.

Responsibility:

- Stores short known instructions for selected application/capability pairs.

### `scan_state`

Columns:

- `platform TEXT PRIMARY KEY`
- `last_successful_scan_at TEXT NOT NULL`
- `scanner_version INTEGER NOT NULL`

Responsibility:

- Stores the latest successful scan marker for each platform.
- Lets the Rust device-analysis service decide whether the persisted SQLite
  cache can be reused or a full scan is required.
- Is not scan history; there is only one row per platform.

### `application_settings`

Columns:

- `key TEXT PRIMARY KEY`
- `value TEXT NOT NULL`
- `updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP`

Responsibility:

- Stores small backend-owned application settings.
- Currently stores the selected evaluated local intent model under
  `local_model.selected_model`.
- Does not store query history, feedback history, or model artifacts.

Current seed data:

- 12 capabilities.
- 20 curated applications.
- 30 application-capability mappings.
- 24 capability examples: 12 English and 12 Ukrainian.
- 12 short application instructions.
- 0 seeded detected applications.
- 0 seeded application metadata records.
- 0 seeded documentation source records.
- 0 seeded capability evidence records.
- 0 seeded application settings.

Current runtime database location:

- The database file is created in the Tauri application data directory.
- The current macOS development path is
  `/Users/andriipichkorskiy/Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3`.

## 15. Future SQLite Notes

The metadata/documentation/evidence persistence tables are now implemented.
Future schema work may still add richer application aliases if matcher
requirements need them. Query history and feedback storage remain intentionally
out of scope for the current MVP foundation.

## 16. Current vs Planned Implementation Status

| Component                                | Status                                        |
| ---------------------------------------- | --------------------------------------------- |
| React command-palette UI                 | Implemented with diagnostic scan panel        |
| Reusable MVP UI components/states        | Implemented                                   |
| Frontend Tauri service layer             | Implemented                                   |
| Tauri IPC                                | Implemented                                   |
| Rust backend structure                   | Implemented                                   |
| SQLite initialization                    | Implemented                                   |
| SQLite migrations                        | Implemented                                   |
| Repository layer                         | Implemented                                   |
| Curated capability/application seed      | Implemented                                   |
| Database-backed catalog/test access      | Implemented                                   |
| Database-backed main CommandPalette flow | Implemented for recommendations + diagnostics |
| Diagnostic scan-results view             | Implemented                                   |
| SQLite scan cache                        | Implemented with 24h TTL and versioning       |
| Platform adapter abstraction             | Implemented                                   |
| macOS adapter module                     | Implemented with application scanning         |
| Windows adapter module                   | Implemented with registry scanning            |
| Linux adapter module                     | Implemented with `.desktop` scanning          |
| Real Windows/Linux discovery behavior    | Basic implementation                          |
| Real macOS application scanner           | Implemented                                   |
| System-tool scanner                      | Planned                                       |
| Application normalization/catalog match  | Implemented deterministic matching            |
| Metadata collection                      | Implemented for macOS local bundles           |
| Documentation discovery                  | Implemented for bounded macOS local docs      |
| Capability evidence table/model          | Implemented schema and repository API         |
| Deterministic capability resolver        | Implemented                                   |
| Query normalization                      | Implemented                                   |
| Keyword intent baseline                  | Implemented                                   |
| Lightweight local model                  | Implemented with Ollama provider + fallback   |
| Candidate resolver                       | Implemented                                   |
| Deterministic ranking                    | Implemented                                   |
| Recommendation explanation generation    | Implemented in backend/IPC pipeline           |
| End-to-end recommendation pipeline       | Implemented in backend/IPC                    |
| Application launcher                     | Planned                                       |
| Screen capture/OCR                       | Planned                                       |

## Current Repository Modules

Frontend:

- `src/App.tsx`: root shell and development-only IPC status badge.
- `src/features/command-palette/CommandPalette.tsx`: compact UI shell whose
  primary task input calls the real recommendation pipeline and whose secondary
  diagnostic section remains separate.
- `src/features/diagnostics/ScanDiagnosticsPanel.tsx`: compact diagnostic view
  for real persisted device-analysis results.
- `src/features/diagnostics/diagnosticFilter.ts`: simple client-side filter for
  already-loaded diagnostic application records.
- `src/features/local-model/LocalModelStatusPanel.tsx`: compact optional Local
  AI status/setup strip for Ollama availability, evaluated model selection, and
  explicit recommended-model download.
- `src/components/ui`: reusable `Button`, `Input`, and `Spinner`.
- `src/components/states`: reusable loading, empty/no-results, and error
  states.
- `src/features/recommendations`: real pipeline recommendation item/list UI and
  display-only presentation helpers for capability labels, match-strength text,
  backend reason display, availability badges, and disabled action state.
- `src/features/instructions`: instruction panel UI.
- `src/features/screen-analysis`: permission dialog UI state.
- `src/services/tauri.ts`: typed Tauri IPC wrappers.
- `src/services/ipcSmokeCheck.ts`: development-only IPC smoke check.
- `src/types`: frontend IPC and recommendation types.

Rust/Tauri:

- `src-tauri/src/lib.rs`: Tauri builder, database initialization, seed startup,
  command registration.
- `src-tauri/src/application_matching.rs`: platform-independent deterministic
  matching between discovered applications and curated catalog records.
- `src-tauri/src/query_normalization.rs`: deterministic user-query
  normalization for intent detection, including Unicode normalization,
  conservative punctuation cleanup, language detection, and English token
  stemming.
- `src-tauri/src/keyword_intent_engine.rs`: deterministic keyword/rule baseline
  that consumes `NormalizedQuery`, validates rule/example capability IDs against
  the catalog, scores seeded examples plus explicit English/Ukrainian rules, and
  returns matched or unknown intent results with alternatives and match details.
- `src-tauri/src/local_model_intent.rs`: local intent model provider boundary,
  Ollama provider, evaluated model list, selected-model status/persistence
  helpers, structured output validation, keyword fallback orchestration, and
  ignored real-model benchmark and pipeline smoke runners.
- `src-tauri/src/application_evidence_collection.rs`: service that collects
  metadata and local documentation for persisted detected applications and
  stores it through the repository layer.
- `src-tauri/src/application_capability_resolution.rs`: deterministic resolver
  that converts curated mappings and strong local evidence into
  `capability_evidence` for detected applications.
- `src-tauri/src/candidate_resolution.rs`: deterministic candidate resolver
  that validates capability IDs, reads persisted evidence for detected
  applications, deduplicates evidence rows into one candidate per detected
  application, preserves provenance for ranking, and does not rank candidates.
- `src-tauri/src/recommendation_ranking.rs`: deterministic ranking engine that
  consumes resolved candidates, computes a non-probabilistic 0-100 ranking score
  from persisted candidate facts, preserves structured score factors, and
  returns at most three recommendations.
- `src-tauri/src/recommendation_explanation.rs`: deterministic explanation
  generator that translates ranked recommendation factors and strongest
  persisted evidence into structured English/Ukrainian reason rows without
  changing ranking semantics.
- `src-tauri/src/recommendation_pipeline.rs`: application-level orchestration
  service that accepts a raw query, normalizes it, runs the hybrid
  local-model-with-keyword-fallback intent stage, resolves detected local
  candidates, ranks them, generates structured explanations, and returns an
  explicit structured pipeline status.
- `src-tauri/src/device_analysis.rs`: cache-aware orchestration for scanning,
  matching, metadata/documentation collection, capability resolution, scan-state
  updates, and manual force refresh.
- `src-tauri/src/detected_application_sync.rs`: orchestrates scanner output,
  catalog matching, detected application upsert, platform-scoped pruning, and
  persisted state reads.
- `src-tauri/src/scan_diagnostics.rs`: aggregates persisted scan diagnostics
  and cache state for the frontend without duplicating domain joins in React.
- `src-tauri/src/commands/mod.rs`: Tauri command handlers and DTO mapping.
- `src-tauri/src/database/mod.rs`: database path, initialization, debug smoke
  check entry points.
- `src-tauri/src/database/schema.rs`: SQLite schema initialization.
- `src-tauri/src/database/repository.rs`: repository queries and upserts.
- `src-tauri/src/database/models.rs`: Rust records used by repository logic.
- `src-tauri/src/database/seed.rs`: idempotent seed data and seed tests.
- `src-tauri/src/platform/mod.rs`: shared platform trait, types, errors, and
  current adapter resolver.
- `src-tauri/src/platform/macos.rs`: bounded macOS `.app` scanner and minimal
  macOS adapter.
- `src-tauri/src/platform/macos_metadata.rs`: macOS `Info.plist` metadata and
  bounded local documentation collector.
- `src-tauri/src/platform/windows.rs`: basic Windows uninstall-registry
  scanner and minimal Windows adapter.
- `src-tauri/src/platform/linux.rs`: basic Linux `.desktop` scanner and minimal
  Linux adapter.

## Current IPC Commands

Implemented Tauri commands:

- `get_os_info`: returns `platform` and `architecture` through the current
  platform adapter.
- `get_detected_applications`: returns the persisted detected application list
  for the current platform from SQLite without triggering a scan.
- `get_scan_diagnostics`: returns a read-only aggregate of persisted detected
  applications, catalog match status, capability evidence, detected system-tool
  summary, scan warning summary for a fresh run when available, and scan cache
  state without triggering a scan.
- `ensure_device_analysis`: returns fresh-enough SQLite-backed diagnostics or
  runs the full device-analysis pipeline when the cache is missing, stale, or
  produced by an older scanner version.
- `force_device_analysis_rescan`: always runs the full device-analysis pipeline
  and returns updated diagnostics. This is the manual Rescan path.
- `resolve_recommendation_candidates`: validates a capability ID and returns
  detected current-platform candidate tools with persisted supporting evidence.
  The command is read-only and does not rank, launch, infer, or fabricate
  recommendations.
- `rank_recommendations_for_capability`: validates a capability ID through the
  Candidate Resolver, ranks detected current-platform candidates, and returns up
  to three `RankedRecommendation` records with numeric scores and structured
  factors. The command is read-only and does not launch, infer, fuzzy-match, use
  an LLM, or fabricate candidates.
- `get_recommendations_for_query`: accepts one raw natural-language query,
  normalizes it, attempts local-model intent classification through the provider
  boundary, falls back to the Keyword Intent Engine when needed, resolves
  detected local candidates, ranks them, generates deterministic structured
  explanation reasons, and returns a structured `RecommendationPipelineResult`.
  Unknown intent and known intent with no local candidates are explicit
  non-error result statuses and do not fabricate recommendation explanations.
- `get_local_model_runtime_status`: reads optional Local AI provider state from
  the backend, including Ollama availability, local model list, evaluated
  compatibility, selected/recommended model, readiness, version, and non-fatal
  error text.
- `select_local_intent_model`: persists an already-installed evaluated model as
  the selected local intent model. It validates the model through the provider
  and does not download anything.
- `pull_local_intent_model`: explicitly pulls an evaluated model through the
  Ollama provider API after user action, then persists it as selected when the
  pull succeeds. It is not called during application startup.

There are no runtime Tauri commands reserved for fixture data.

## Current Data Source Boundaries

Current SQLite-backed data available to frontend through IPC:

- OS information from Rust.
- Persisted detected applications from SQLite with match method and optional
  catalog application details.
- Aggregated diagnostic scan results from SQLite, including capability evidence
  grouped by detected application and a system-tool summary derived from
  detected applications matched to curated catalog entries marked as system
  tools.
- Scan cache state from SQLite, including latest successful scan timestamp,
  scanner version, current cache version, cache status, and refresh interval.
- Persisted local application metadata and documentation sources collected for
  detected macOS applications; these are backend data for future capability
  inference and are not wired into recommendations yet.
- Persisted deterministic capability evidence from curated mappings and
  conservative local evidence rules.
- Candidate-resolution results derived from persisted detected applications and
  capability evidence for a requested existing capability.
- Ranked recommendation results derived from candidate-resolution output and
  existing candidate/catalog/evidence facts. Scores are deterministic ranking
  utilities with structured factor contributions, not calibrated probabilities.
- End-to-end recommendation pipeline results for raw natural-language queries:
  original query, normalized query, language, tokens, intent metadata, result
  status, candidate count, and explained ranked recommendations where
  available. Explanation reasons are generated in Rust from persisted evidence
  and positive ranking factors, not duplicated in React.
- Local model runtime status derived from the backend provider boundary and the
  selected-model application setting. React can display optional setup state and
  request explicit model selection or pull; it does not discover models by
  scanning the filesystem and does not call Ollama directly.
- Local model prompts receive only query text, normalized query data, detected
  query language, and supported capability records from the catalog. They do
  not receive detected applications, application paths, metadata,
  documentation/evidence rows, candidate lists, ranking factors, launch targets,
  or other device-analysis details.

There is no second hardcoded backend catalog or recommendation fixture in the
runtime React UI.
