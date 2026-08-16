# Local Tool Recommender Architecture

This document describes the current repository architecture and the planned MVP
architecture. It is intended to be useful for future implementation tasks and as
a technical source for the thesis architecture section.

The most important distinction in this document is:

- Current / implemented: present in the repository today.
- Planned for MVP: architectural direction, not implemented yet.

Post-cleanup companion documents:

- `docs/project-state-post-cleanup.md`: concise handoff for the current
  implementation after the Week 4 cleanup.
- `docs/research/week4-codebase-audit.md`: pre-cleanup audit findings and
  rationale.
- `docs/research/week4-cleanup-report.md`: cleanup report, module boundaries,
  and intentionally deferred consolidation work.

The current visible `CommandPalette` connects the main natural-language
recommendation input to the real backend recommendation pipeline while keeping a
separate compact diagnostic device-analysis panel. The diagnostic panel uses
real persisted detected application data for scanner/sync/evidence
verification, and its filter remains a detected-application filter rather than
an intent search box.

## Week 5 architectural update — read this first

Four measured findings changed the architecture during week 5. Where the
sections below contradict this block, **this block is current** and the older
text is retained only as a record of the previous design.

**1. Retrieval is hybrid and document-first, not capability-first.**
Search runs three channels fused by Reciprocal Rank Fusion (`k = 60`):
SQLite FTS5 over document chunks and application metadata, vector search over
document-chunk embeddings, and vector search over capability embeddings. A
per-channel relevance floor is applied before fusion, so a query with no real
match returns nothing rather than the nearest available candidates. Superseded:
the hard specificity gate described in §8 (a hardcoded 25-word action list) was
removed — it made every noun-only query unreachable regardless of score.

**2. Capabilities are read from the OS, never authored.**
The hand-written 12-capability seed catalog is legacy. The capability catalog is
now collected from `/System/Library/Automator/*.action` — 227 actions on the
reference machine, each declaring a name, summary, keywords, an owning
application, and typed input/output (`AMAccepts` / `AMProvides`). Localized
names come from the OS's own `InfoPlist.loctable`. See `AGENTS.md` §26.2 and
`docs/os-derived-capability-catalog.md`.

**3. macOS system applications ship no local documentation.**
Measured: 46 of 46 system apps declare `CFBundleHelpBookFolder`; none ship the
content. Help Viewer fetches it from the network. Consequence: `Info.plist`
metadata is the primary local signal for system applications, not help books.
The local documentation corpus that does exist is third-party developer tooling.
See `docs/research/decision-log-database.md` §8.

**4. Document indexing is independent of Local AI.**
Chunking and FTS indexing run inside the device-analysis scan, before and
independent of LLM enrichment. Previously chunking happened only inside the LLM
analysis loop, so stopping enrichment left the search index empty.

Standing boundaries that did not change:

- Device Knowledge is persisted device-specific state in the existing
  SQLite/repository model, not a separate database or schema abstraction.
- Subsequent starts perform lightweight application inventory reconciliation
  before deciding whether expensive Device Knowledge work is needed.

Changed boundary: a local model provider is now a hard requirement rather than
an optional enhancement. See `AGENTS.md` §26.3. Text below describing a usable
keyword-only degraded mode reflects the previous design.

Schema version is **12**. Tables added since the week 4 text: `document_chunks_fts`,
`application_metadata_fts`, `capabilities_fts`, `capability_io`,
`capability_localizations`, plus `source_application` and `category` columns on
`capabilities` and an `automator` value for `capabilities.origin`.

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

Target MVP pipeline (week 5 revision):

```text
INDEXING — deterministic, no generative model, runs during device analysis

           Platform Adapter + Application Scanner
                              |
                              v
                   Detected Applications
                              |
        +---------------------+---------------------+
        |                     |                     |
        v                     v                     v
 Info.plist metadata   Automator actions    Documentation files
 (NS*UsageDescription, (AMName, AMKeywords, (third-party bundles;
  LSApplicationCategory, AMAccepts/Provides,  system apps ship none)
  localized names)       localized names)             |
        |                     |                       v
        |                     v                  Chunking
        |            Capability Catalog               |
        |                     |                       |
        +---------------------+-----------------------+
                              |
                              v
                    FTS5 index + embeddings
                              |
                              v
                           SQLite

QUERY — seconds

User Query
    |
    v
Normalization (language detection, tokens)
    |
    v
+---------------+-------------------+-------------------+
| FTS5 / BM25   | vector over       | vector over       |
| chunks +      | document chunks   | capabilities      |
| metadata +    |                   |                   |
| capabilities  |                   |                   |
+---------------+-------------------+-------------------+
    |  per-channel relevance floor applied before fusion
    v
Reciprocal Rank Fusion (k = 60)
    |
    v
Top-K matches grouped by detected application
    |
    +--> nothing clears the floor --> explicit "not found"
    |
    v
Single local-model call: select the application and generate
steps, grounded only in the retrieved snippets
    |
    v
Application + steps + citations to the source document
```

Capabilities remain in the model as a ranking facet and a grouping label. They
are no longer a mandatory routing key, so a query with no matching capability
can still return an application backed by document or metadata evidence.

Current status of that target:

- Implemented: React command-palette UI shell, Tauri IPC, Rust commands, shared
  platform adapter abstraction, bounded macOS application scanning,
  basic Windows registry application discovery, basic Linux `.desktop`
  application discovery,
  deterministic application matching against the curated catalog, detected
  application sync into SQLite, SQLite initialization, migrations, repository
  layer, metadata/documentation/evidence persistence schema, a SQLite-backed
  Document Knowledge Index for parsed local document chunks and chunk
  embeddings, macOS local metadata/documentation collection, deterministic
  capability evidence resolution, automatic bounded local-AI capability
  extraction from indexed document chunks and prioritized metadata after base
  device analysis, dynamic capability
  canonicalization, SQLite-backed capability embeddings, semantic capability
  retrieval with OOD rejection,
  optional Qwen shortlist resolution, candidate resolution, deterministic
  ranking, deterministic recommendation explanation generation, SQLite-backed
  scan-state diagnostics, incremental application inventory reconciliation,
  Ollama local-AI provider integration, keyword-fast-path hybrid intent routing,
  selected-model persistence, backend-owned automatic Local AI enrichment
  status, Device Knowledge completeness diagnostics, and seed catalog data.
- Implemented in week 5, in addition to the list above: pattern-based
  `NS*UsageDescription` / `LSApplicationCategoryType` metadata collection;
  document chunking and FTS indexing decoupled from Local AI enrichment; SQLite
  FTS5 indexes over document chunks, application metadata, and the capability
  catalog; lexical retrieval with prefix matching and FTS5 `snippet()` excerpts;
  Reciprocal Rank Fusion across lexical and vector channels with per-channel
  relevance floors; a shared dimension-guarded vector math module; the macOS
  Automator capability collector with localized names and typed I/O edges; and
  an additive `documentMatches` field on the pipeline result so evidence can be
  returned when no capability resolves.
- Planned: linking Automator capabilities to detected applications through
  `AMApplication` (211 of 227 actions name one, but no `capability_evidence`
  rows exist for them yet); embedding `application_metadata` so a query in one
  language can reach metadata written in another; localized application display
  names; grounded step generation at query time; system-tool discovery;
  application launching; Windows/Linux metadata collectors; official online
  documentation as a fallback for system applications that ship none.
- Deferred: screen capture and OCR, the visual walkthrough (`AGENTS.md` §23).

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
  can explicitly start an Ollama model pull for the selected generative model or
  the semantic embedding model. It does not perform HTTP calls to Ollama
  directly from React.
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
queries and does not rank applications. It can show dynamic capability catalog
counts, embedding index status, Device Knowledge completeness, automatic Local
AI enrichment execution state, documentation-analysis status/errors, and can
start a bounded explicit documentation capability-analysis pass for development
verification. Normal first-run Device Knowledge creation no longer depends on
that button because `ensure_device_analysis` schedules the same enrichment
service automatically after the base analysis succeeds.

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
- `ensure_device_analysis` performs bounded lightweight application inventory
  discovery on startup even when the previous scan-state marker is still fresh.
  It compares the current scanner output with persisted detected applications
  and only runs expensive metadata/documentation/evidence work for applications
  classified as new or updated.
- `force_device_analysis_rescan` is the explicit manual refresh path. It uses
  the same reconciliation logic: it forces current inventory discovery, but an
  unchanged inventory reuses persisted Device Knowledge instead of rebuilding
  every application's metadata, documentation, evidence, and Local AI analysis.
- `get_detected_applications` reads the latest persisted detected application
  state for the current platform without scanning.
- Seed data does not populate `detected_applications`.

## 4.1 Device Knowledge Lifecycle

`Device Knowledge` is the persisted device-specific knowledge used by the
recommendation system. In the current repository it is an architectural/product
concept over the existing SQLite tables and repository APIs, not a separate
database, schema, or parallel cache.

Conceptually, Device Knowledge includes relevant persisted state such as:

- detected applications;
- application metadata;
- local documentation sources;
- parsed document chunks;
- document chunk embeddings;
- capability evidence;
- seeded and discovered canonical capabilities;
- capability embeddings;
- documentation analysis state.

The distinction between reference catalog knowledge, detected device state, and
capability evidence remains mandatory:

```text
Curated/reference catalog != detected applications != capability evidence
```

A curated catalog row does not prove installation. A detected application does
not prove capability support. A capability proposal from Local AI is not
authoritative Device Knowledge until backend validation/canonicalization and
evidence persistence have accepted it.

### Current implementation

The current first-run/device-analysis lifecycle is cache-aware, automatically
starts bounded Local AI enrichment after a valid base analysis, and uses
application-level reconciliation on subsequent starts and manual rescans:

```text
ensure_device_analysis
      |
      v
bounded platform inventory discovery
      |
      v
compare with persisted detected_applications
      |
      v
classify unchanged / new / updated / removed
      |
      v
unchanged -> reuse persisted Device Knowledge
new       -> persist, collect metadata/docs, resolve deterministic evidence
updated   -> preserve detected ID, replace affected derived state after collection
removed   -> prune current detected state and dependent device-specific rows
      |
      v
update scan_state only after successful reconciliation
      |
      v
schedule targeted non-blocking Local AI enrichment for new/updated docs
```

Current reconciliation behavior:

- Startup no longer lets a fresh 24-hour scan marker hide newly installed or
  removed applications. It performs a bounded platform inventory discovery and
  compares identity/state against SQLite.
- Application identity uses the deterministic detected-application ID generated
  from platform plus stable application identifier when present. If no stable
  identifier is available, it falls back conservatively to platform plus stable
  path. Display-name similarity is not used for reconciliation.
- Update detection compares the persisted/current catalog match, normalized
  identifier, match method, display name, path, version, and platform. The
  `detected_at` timestamp is not part of update detection.
- Unchanged applications keep their existing `detected_applications` row and
  database ID. Metadata collection, documentation discovery, deterministic
  evidence resolution, and Local AI enrichment are not rerun for unchanged
  applications.
- New applications are persisted, catalog-matched, collected, resolved through
  deterministic evidence rules, and then targeted for automatic Local AI
  enrichment only when they have persisted documentation sources.
- Updated applications with the same logical identity preserve their
  `detected_applications.id`. The service collects replacement local evidence
  first, then inside a transaction updates the detected row, deletes only that
  application's derived metadata/documentation/evidence/analysis state, persists
  replacement metadata/docs, and reruns deterministic evidence resolution for
  that application.
- If an updated macOS application's replacement collection is not safe because
  the scanned bundle became stale, malformed, or unreadable before collection,
  previous valid detected state and derived knowledge are preserved and the
  warning is surfaced through diagnostics. The app remains eligible for retry on
  a later inventory check.
- Removed applications are deleted from current detected state only after a
  successful current inventory. SQLite foreign keys remove dependent
  device-specific metadata, documentation sources, documentation-analysis state,
  and capability evidence. Curated catalog rows, seeded capabilities, discovered
  canonical capabilities, and embeddings for still-valid capabilities are not
  removed merely because one detected application disappeared.
- `local_ai_documentation` evidence is produced by the shared
  `device_knowledge` enrichment service. `ensure_device_analysis` and manual
  Rescan schedule that service in the background only for new/updated
  applications that produced persisted documentation sources; the diagnostic
  `analyze_dynamic_capabilities` command can still run the same service
  explicitly over the platform.
- The shared `device_knowledge` service owns the process-local automatic Local
  AI enrichment execution status. The observable execution states are
  `scheduled`, `running`, `ready`, `degraded`, `failed`, and `cancelled`.
- Device Knowledge completeness is reported separately as `ready`, `indexing`,
  or `partial`, so a Local AI problem does not make the base device analysis look
  failed.
- Local AI provider readiness, enrichment execution state, and Device Knowledge
  completeness are distinct. For example, Ollama unavailable means Local AI
  enrichment is degraded and Device Knowledge is partial, while base Device
  Knowledge and seeded Keyword Fast Path behavior remain usable where persisted
  evidence exists.
- Transient `scheduled`/`running` status lives in process memory and is not
  persisted. After restart, diagnostics reconstruct ready/partial/degraded
  status from persisted Device Knowledge plus current Local AI provider/model
  readiness.
- The scan marker is updated only after discovery, sync, collection, and
  deterministic capability resolution for affected safe applications succeed.
- If a fatal inventory discovery refresh fails while an older cache exists, the
  previous persisted state is preserved, removals are not reconciled, the scan
  marker is not advanced, and diagnostics include the refresh error.

`documentation_analysis_state` provides source-level reuse for both automatic
and explicit Local AI analysis: a documentation source already marked
`succeeded` is skipped when the source content hash, extraction model, and
embedding model are unchanged. A changed source, changed extraction model,
changed embedding model, or previous failed state is eligible for analysis
again. Automatic and explicit analysis use the same bounded drain: the eligible
pending/stale set is processed in deterministic batches until the current scope
is complete, cancellation is requested, or a provider-wide failure stops the
run. User cancellation is represented as `cancelled`, not as provider failure:
completed source outcomes remain persisted, untouched sources remain pending for
Continue analysis, and Device Knowledge is reported as partial but usable.

### Current first-run lifecycle

The current first-run Device Knowledge lifecycle is:

```text
First application run
      |
      v
Initialize SQLite / seed reference data
      |
      v
Discover installed applications
      |
      v
Persist detected applications
      |
      v
Collect supported metadata and local documentation
      |
      v
Resolve deterministic evidence
      |
      v
Run Local AI documentation analysis where required
      |
      v
Backend validation + capability canonicalization
      |
      v
Persist capability evidence
      |
      v
Ensure capability embeddings
      |
      v
Device Knowledge ready
```

Current first-run behavior:

- Local AI is required for full dynamic capability discovery and full semantic
  coverage, but not for every application function.
- Seeded/reference Keyword Fast Path queries remain usable when Local AI or
  Ollama is unavailable.
- Valid persisted deterministic evidence in SQLite may still support
  recommendations where available.
- If Local AI is unavailable, Device Knowledge may become partial/degraded
  rather than complete.
- The command palette exposes Device Knowledge readiness as a compact
  product-facing status near the task input, so partial/degraded knowledge is
  visible without sending the user into diagnostics.
- Local AI analysis is scheduled in the background after base analysis and does
  not block the primary recommendation UI while eligible documentation is drained
  in bounded batches.
- `DEFAULT_ANALYSIS_SOURCE_LIMIT` is a per-batch documentation-source bound, not
  a total coverage cap. Fresh succeeded `documentation_analysis_state` rows are
  checked before a source enters a batch, so reused sources do not consume batch
  quota and are not rewritten as `skipped`.
- When Local AI is unavailable, the product status presents Device Knowledge as
  partially ready, keeps keyword-supported tasks usable, and links to the
  existing Local AI setup panel instead of installing or pulling models
  automatically.
- A process-local guard prevents concurrent automatic/manual Local AI enrichment
  runs for the same platform. Duplicate attempts become a recoverable no-op.
- Automatic and manual enrichment share the same runtime status. A manual
  Analyze docs request made while automatic enrichment is running observes the
  existing running state instead of starting a competing analysis job.
- A user Stop request is backend-owned by the same service. Cancellation is
  checked before batches, before sources, before Local AI requests, after
  in-flight requests complete, and before the next batch. The app does not kill
  Ollama, reset SQLite, delete accepted evidence, or mark untouched sources as
  failed.
- The product status strip can stop scheduled/running enrichment and can
  continue a cancelled run through the same analysis path. Continue resumes from
  persisted `documentation_analysis_state` and processes only pending/stale
  sources.
- If Local AI provider/model/embedding infrastructure is unavailable, the status
  is degraded/partial; the application does not install Ollama, pull models, or
  delete previously accepted Local AI evidence.
- The lifecycle remains local-first. It does not imply a cloud-AI dependency,
  online crawling, or continuous filesystem monitoring.

### Current Week 4 subsequent-start lifecycle

The implemented subsequent-start lifecycle is application inventory
reconciliation rather than unconditional expensive re-analysis:

```text
Application startup
      |
      v
Lightweight application inventory scan
      |
      v
Compare current identity/state with persisted SQLite state
      |
      v
Classify applications as unchanged / new / updated / removed
      |
      v
Process only affected applications and sources
      |
      v
Reuse unchanged valid Device Knowledge
      |
      v
Update affected Device Knowledge
```

Implemented reconciliation rules:

- Unchanged applications reuse persisted metadata, documentation, evidence,
  embeddings, and successful analysis state while still valid. The scanner may
  run, but unchanged applications are not upserted merely to refresh
  `detected_at`. A lightweight curated-catalog evidence refresh may still run
  for unchanged applications so newly seeded catalog mappings become persisted
  `capability_evidence` without recollecting metadata, rereading local
  documentation, or invoking Local AI.
- New applications are persisted, collected, analyzed where required, and
  indexed through the existing Device Knowledge pipeline.
- Updated applications recollect only affected metadata/documentation and
  invalidate only the updated application's stale derived state after
  replacement local evidence has been collected.
- Removed applications are pruned from current detected-device state and
  dependent device-specific knowledge according to repository ownership rules.
- Removing a detected application does not remove unrelated seeded/reference
  catalog knowledge.
- For documentation sources, content hash plus extraction model plus embedding
  model determine whether successful Local AI analysis can be reused. After the
  Document Knowledge Index implementation, that source hash is based on the
  parser/input version, deterministic chunk hashes, source identity, and
  prioritized metadata summary rather than the old clipped source prefix.
- The same successfully processed source/model combination is skipped by
  `documentation_analysis_state`.
- Changed sources or relevant model changes are eligible for re-analysis.
- Manual Rescan forces a fresh inventory discovery, but does not imply
  unnecessary Local AI re-analysis of unchanged inputs.
- Failed fatal inventory refresh is not recorded as a successful fresh state;
  where possible, previous valid Device Knowledge remains usable.
- The implementation does not add scan history, continuous filesystem
  monitoring, broad filesystem crawling, online crawling, or cloud AI.
- macOS has full MVP reconciliation plus metadata/documentation collection.
  Windows and Linux participate in inventory classification where their scanner
  identity/path/version output supports it, but deep metadata/documentation
  collection remains explicitly unimplemented for those platforms.

### Scan cache policy

SQLite is the persistent scan cache. There is no separate in-memory cache layer.

The `scan_state` table stores one latest successful scan marker per platform:

- `platform`
- `last_successful_scan_at`
- `scanner_version`

The current cache version is `SCAN_CACHE_VERSION = 1`. The default refresh
interval is 24 hours. After incremental reconciliation, this marker no longer
allows startup to skip bounded application inventory discovery. Normal startup
still runs the platform scanner, compares the current inventory with SQLite,
and then decides whether any expensive Device Knowledge work is needed.

The cache status remains useful diagnostics:

- `missing`: no successful inventory reconciliation has been recorded for the
  platform.
- `stale`: the previous successful marker is older than the configured refresh
  interval.
- `versionMismatch`: the stored scanner version differs from the current
  scanner version.
- `fresh`: the latest successful inventory reconciliation marker is current.

The `last_successful_scan_at` value is written only after fatal-free inventory
discovery, reconciliation, detected application persistence/pruning, and
required affected metadata/documentation collection plus deterministic
capability-evidence resolution succeed. The database mutation phase runs inside
a transaction after application discovery and replacement local-evidence
collection have completed. If an automatic refresh fails while an older cache
exists, the previous SQLite state is preserved and the diagnostics response
includes the refresh error.

Recoverable scanner issues do not make an inventory scan fail when usable
applications remain available. Fatal platform errors, including unsupported
platform discovery, stop the refresh and do not update `last_successful_scan_at`.

A successful reconciliation represents the current device snapshot for the
platform without rebuilding unchanged knowledge: detected applications missing
from the latest successful scanner output are pruned, unchanged applications are
left untouched, and only new/updated applications have derived
metadata/documentation/evidence refreshed.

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
current device by a platform scanner.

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
- The collector is connected after inventory reconciliation through the shared
  device-analysis pipeline. It runs only for applications classified as new or
  safely updated; unchanged applications reuse persisted metadata and
  documentation sources.
- Windows/Linux metadata and documentation collectors are not implemented.
- `application_metadata` stores key/value metadata for a concrete
  `detected_applications` row.
- `documentation_sources` stores deterministic documentation references for a
  concrete `detected_applications` row.
- Before the Document Knowledge Index implementation, deterministic rules and
  Local AI extraction effectively depended on a small bounded text prefix from
  one documentation source plus an arbitrary clipped metadata prefix. That weak
  input could degrade to title-only content for sources such as unresolved Help
  Book references.
- Current implementation after the Document Knowledge Index card: local
  documentation sources are resolved, parsed as supported text/HTML, normalized,
  deterministically chunked, persisted in `document_chunks`, and embedded in
  `document_chunk_embeddings`. Empty or unresolved sources are not converted
  into title-only documentation evidence.
- Deterministic capability rules read normalized parsed document text and only
  match explicit phrases for existing seeded capabilities.
- A bounded Local AI analysis service reads indexed document chunks plus a
  deterministic source-aware metadata summary, asks Qwen3 1.7B for structured
  capability proposals, and persists only backend-validated accepted evidence.
  Automatic enrichment is targeted to new/updated applications that produced
  persisted documentation sources, and the per-batch source limit is applied to
  pending sources after fresh analysis-state reuse. Within a source, indexed
  chunks can contribute multiple bounded extraction calls, so one application or
  document set may produce multiple capabilities. Old unchanged applications do
  not consume targeted batch quota, and affected applications with more than one
  batch of pending sources are drained during the same enrichment run. The
  diagnostic `analyze_dynamic_capabilities` command still runs the same shared
  service explicitly over the platform. The prompt instructs the model to use
  only the supplied chunk/source, avoid general application knowledge, return
  JSON only, and never assign persistent IDs.
- Documentation analysis is incremental through
  `documentation_analysis_state`, which records the source content hash,
  extraction model, embedding model, status/error, counts, and analysis time.
  Sources already processed successfully with the same hash/model pair are
  skipped.
- The backend now exposes a domain retrieval API over persisted chunk embeddings:
  query text or a query embedding plus optional detected-application scope
  returns top relevant chunks with detected application, documentation source,
  chunk identity, snippet, similarity score, and provenance. This API is
  implemented for capability discovery and future grounded walkthroughs; no
  walkthrough UI is implemented yet.
- Online crawling, downloads, arbitrary user-file RAG, and continuous
  background filesystem monitoring are not implemented.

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
- Preview has curated `image.ocr` support based on official Apple Preview
  documentation for Live Text in photos and text recognition in image-based
  PDFs. This remains catalog evidence only until the detected local Preview row
  is materialized into `capability_evidence`.
- `capability_evidence` exists for evidence tied to a concrete detected
  application and an existing capability.
- The `capabilities` table now stores seeded and discovered canonical
  capabilities in one catalog. Existing seeded IDs remain stable; discovered
  IDs are backend-generated deterministic `discovered.*` IDs.
- A deterministic capability resolver creates `capability_evidence` for real
  detected applications from matched curated mappings.
- The resolver can also create evidence from conservative metadata rules over
  explicit `NSServices` operation text and from explicit local documentation
  phrases found in bounded local text/HTML sources.
- The dynamic local-AI path creates `CapabilityProposal` values from bounded
  indexed document chunks and prioritized metadata, canonicalizes them against
  existing capabilities, and then either reuses an existing capability or
  creates a new backend-owned discovered capability.
- Accepted local-AI evidence is persisted in `capability_evidence` with
  inference method `local_ai_documentation`, document-chunk source provenance,
  a short evidence summary, and a fixed MVP confidence of `0.72`. The
  corresponding `documentation_analysis_state` row records the Qwen extraction
  model and embedding model used for that source.
- Capability embeddings are stored in SQLite in `capability_embeddings` as
  cached local vectors keyed by capability ID, embedding model/tag, and source
  text hash. Embeddings are recomputed only when the canonical capability text
  or embedding model/tag changes.
- Document chunk embeddings are stored in SQLite in
  `document_chunk_embeddings` as cached local vectors keyed by chunk ID,
  embedding model/tag, and source text hash. Embeddings are reused for unchanged
  chunk text/model pairs and recomputed when chunk text, parser/chunker version,
  or embedding model/tag changes.
- Canonicalization combines normalized names/descriptions, conservative token
  overlap, a small seeded OCR alias rule, and semantic similarity where cached
  embeddings are available. Weak matches do not force a merge.
- Broad document/content type support alone does not create operation
  capability evidence.
- Application names alone do not create capability evidence.
- Confidence values are fixed by evidence type: curated mappings reuse the
  curated mapping confidence, metadata rules use `0.80`, documentation rules
  use `0.85`, and local-AI documentation extraction uses `0.72`.
- The local model proposes semantics only. Backend code validates source IDs,
  rejects model-assigned persistent IDs, controls canonical IDs, and performs
  all SQLite writes. The seeded 12-capability subset remains a Keyword Fast Path
  and reference ontology subset, not the full device capability universe.

Long-lived evidence invariant:

```text
detected application
      |
      v
source-aware metadata/documentation
      |
      v
deterministic interpretation or bounded Local AI interpretation
      |
      v
backend validation / canonicalization
      |
      v
capability_evidence
```

Do not create a second parallel evidence system for dynamic capabilities.
Application names alone must never prove a capability, and generic file-type
support alone must never prove a specific operation. Local-AI-produced
capability proposals become usable only after backend validation and
provenance-preserving evidence persistence.

## 8. Intent Detection Architecture

> **Partly superseded in week 5.** Three changes apply to everything below.
>
> The hard specificity gate is gone. `query_is_specific_enough_for_semantic_acceptance`
> and its hardcoded 25-word bilingual action list were removed: a one- or
> two-token query was rejected before its similarity score was ever consulted,
> which made every noun-only query (`мікрофон`, `скріншот`, `pdf`) unreachable
> no matter what the catalog contained. Short queries now get a modest threshold
> increase instead of a categorical rejection.
>
> Intent resolution is no longer the only path to an answer. Hybrid retrieval
> runs alongside it and populates `documentMatches`, so a query that resolves to
> no capability can still return applications backed by document or metadata
> evidence. `rejectionReason` reports which stage rejected a query
> (`gate_rejected`, `below_min_score`, `no_candidates`, `semantic_unavailable`,
> `documents_found`) and is surfaced in the UI.
>
> The keyword engine is no longer described as a usable degraded mode. A local
> model provider is required (`AGENTS.md` §26.3), and the seeded capability
> catalog the keyword engine is built from is legacy (`AGENTS.md` §26.2).

Implemented production intent flow (pre-week-5 design, retained for reference):

```text
Natural-language query
        |
        v
Normalization
        |
        v
Keyword Intent Engine
        |
        v
Accepted seeded capability?
   | yes                 | no
   v                     v
Keyword fast path        Query Embedding
   |                     |
   v                     v
Capability       Semantic search over canonical capabilities
                         |
                         v
              High score + clear margin?
             | yes                 | no / ambiguous
             v                     v
        Semantic capability  Qwen3 1.7B shortlist resolver
                                     |
                                     v
                              Capability or null
        |
        v
Candidate Resolver or UnknownIntent
```

The keyword/rule engine is:

- The primary production fast path for the stable seeded MVP ontology.
- A model-free path for seeded capabilities when Ollama or embedding
  infrastructure is unavailable.
- The degraded-mode path for known seeded/reference tasks when Local AI is not
  available.
- A deterministic fallback in legacy semantic/local compatibility code.
- A regression/evaluation baseline.

The Keyword Engine is intentionally not expanded from dynamically discovered
capabilities. Dynamic/discovered capabilities remain reachable through semantic
retrieval over the canonical capability catalog after a keyword miss.

Keyword misses do not automatically mean an unsupported task. They mean the
fixed seeded ontology could not resolve the query, so semantic retrieval may
still find an evidence-backed discovered capability or an uncovered paraphrase.

Local AI is used for:

- Qwen3 1.7B structured extraction from bounded persisted documentation and
  metadata.
- Qwen3 1.7B optional resolution when semantic retrieval returns a close
  shortlist.
- Qwen3 Embedding 0.6B semantic embeddings for query/capability retrieval.

Local AI is required for full dynamic capability discovery and full semantic
coverage. It is not merely an optional enhancement for those functions.
However, it is not required for every application function: accepted seeded
Keyword Fast Path requests can still proceed to Candidate Resolution without
Ollama, embeddings, or the Qwen shortlist resolver.

The local models must not:

- Create arbitrary capabilities.
- Assign persistent capability IDs.
- Write unvalidated application-capability relationships.
- Launch applications.
- Execute commands.
- Be treated as the source of truth for OS/application functionality.
- Recommend applications directly.
- Influence final ranking scores or order.
- Receive detected applications, local paths, evidence rows, ranking scores,
  launch targets, or other device-analysis data in the query path. The
  documentation extraction path receives only bounded source-aware
  documentation/metadata input.

Backend/domain code remains responsible for validating source identifiers and
source availability, capability canonicalization/deduplication, persistent
capability IDs, capability-evidence persistence, candidate eligibility,
deterministic ranking, and recommendation explanations.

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
- `src-tauri/src/capability_discovery/` implements dynamic capability
  extraction, canonicalization, embedding cache management, semantic capability
  retrieval, OOD rejection, and optional shortlist resolution as a split module
  family with one stable public API.
- Capability extraction is deliberately bounded for the current MVP: each model
  request receives one persisted document chunk plus a bounded prioritized
  metadata summary. A source may produce multiple chunk requests, and each chunk
  request may return a small bounded proposal set. The backend maps model output
  back to persisted source/chunk provenance before writing evidence, so the
  model does not assign authoritative SQLite IDs.
- Production recommendation intent now runs the Keyword Intent Engine first.
  Accepted keyword matches take the `keywordFastPath` only when the matched
  capability ID exists and belongs to the seeded/reference ontology. That fast
  path selects only the capability; the Candidate Resolver still requires
  persisted evidence from real detected applications before any recommendation
  can be returned.
- If the Keyword Engine returns unknown, the pipeline runs semantic retrieval
  over the full canonical `capabilities` table, including discovered
  capabilities. This preserves dynamic capability support and semantic
  paraphrase coverage without adding dynamic names to keyword rules.
- Keyword-supported requests do not require Ollama, do not call the embedding
  provider, and do not invoke the Qwen shortlist resolver. If a keyword fast
  path capability has no eligible local candidates, the result is
  `noCandidates`; the pipeline does not reinterpret the query through semantic
  retrieval to manufacture another recommendation.
- If keyword misses and semantic retrieval is available but the best match is
  below the relevance threshold, the result is `unknownIntent` instead of
  forcing the nearest capability.
- The semantic fast path accepts a high-scoring capability only when it has a
  clear margin over the second result. Ambiguous high-relevance shortlists are
  sent to Qwen3 1.7B, but only with the top retrieved capability IDs,
  names/descriptions, and the user query. The resolver may return one shortlist
  ID or `null`; it cannot create capabilities and cannot select outside the
  shortlist.
- Semantic similarity is treated as match strength, not a calibrated
  probability. Thresholds are conservative MVP constants and require later
  evaluation calibration.
- `src-tauri/src/local_ai.rs` implements the runtime Local AI provider
  boundary. It defines `LocalModelProvider`, the Ollama-backed provider,
  evaluated compatible generative model metadata, selected-model runtime
  status, structured generation helpers, embedding API access, and the
  process-local inference gate shared by Ollama-backed generation and embedding
  calls. The historical closed-set classifier now lives only in test/evaluation
  code.
- `OllamaProvider` is the first implemented provider. Ollama-specific endpoint
  handling, local model listing, model pull, generation request/response
  parsing, and running-model/memory benchmark access stay inside the provider
  layer.
- Runtime Ollama generation and embedding calls are serialized by one
  backend-owned process-local gate with concurrency 1, so documentation
  extraction, capability embeddings, semantic query embeddings, and Qwen
  shortlist resolution cannot start concurrent heavy Local AI requests from this
  application. The deterministic Keyword Fast Path does not acquire this gate.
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
  generative models, recommended model, recommended embedding model, embedding
  readiness, and optional error text.
- Local model runtime status is provider/model readiness only. It is not the
  same as automatic enrichment execution state and does not by itself describe
  whether persisted Device Knowledge is usable.
- Automatic Local AI enrichment execution state is backend-owned by
  `device_knowledge` and exposed through scan diagnostics. Device Knowledge
  completeness is derived from that runtime state, persisted documentation
  analysis/evidence, and current provider readiness.
- The centralized evaluated model list currently includes `qwen3:0.6b`,
  `qwen3:1.7b`, `gemma3:1b`, and `gemma3:270m`. Production semantic shortlist
  resolution only uses evaluated compatible generative models.
- Benchmarking on 2026-08-11 selected `qwen3:1.7b` as the recommended Ollama
  model because it had the strongest measured Ukrainian, English, and overall
  accuracy on the 120-query bilingual dataset. The benchmark report lives at
  `docs/research/local-intent-model-evaluation.md`.
- Semantic retrieval uses one selected local embedding model for this MVP:
  `qwen3-embedding:0.6b`. It was selected because it is local/Ollama-compatible,
  multilingual for Ukrainian and English use cases, small enough for an
  optional MVP model, and Apache-2.0 licensed. It is not pulled at startup.
- Model setup is optional and non-blocking. Application startup does not install
  Ollama, pull a model, block on AI setup, or prevent keyword fast-path intent
  matching.
- Explicit model downloads use the provider-backed Ollama pull API after user
  action. The app does not run `ollama pull` as an arbitrary shell command,
  execute installation scripts, request sudo/admin privileges, or silently
  install Ollama.
- The previous unconditional closed-set Qwen classifier over all supported IDs
  remains isolated under `src-tauri/tests/evaluation/` for
  benchmark/compatibility code, but it is no longer production-compiled or used
  by the recommendation path.
- Intent provenance is preserved through `method`: `keywordFastPath` for
  accepted seeded production keyword routing, `keyword` for standalone baseline
  classification, `semantic` for semantic fast-path retrieval,
  `semanticShortlistResolver` for Qwen shortlist resolution, `localModel` for
  legacy closed-set compatibility code, and `keywordFallback` when legacy or
  semantic/local failure handling falls back to keyword classification. In the
  production pipeline, a keyword miss followed by semantic infrastructure
  failure is surfaced as `semanticUnavailable` rather than `unknownIntent`.
- Local-model confidence remains an uncalibrated model-reported match strength
  in the legacy path. It must not be presented as a statistical probability.
- The selected local model is persisted in SQLite application settings under
  `local_model.selected_model`. A missing persisted model falls back to keyword
  behavior and is surfaced in local-model runtime status; it is not pulled
  automatically.
- The intent evaluation dataset in `evaluation/intent-dataset/queries.json` is
  test-only coverage data. It is loaded only by Rust tests and is not a runtime
  knowledge source. Removing it from a production build does not change runtime
  recommendations.
- `docs/research/evaluation-methodology.md` defines the current evaluation
  methodology and keeps positive supported-intent, OOD, ambiguous, dynamic
  capability, and recommendation fixtures separate. These fixtures are
  evaluation-only and are not prompt examples, keyword rules, runtime
  capabilities, embeddings, detected applications, or recommendation data.
- Ordinary checks validate fixture schemas, metric formulas, and frozen
  recommendation scenarios deterministically. They must not call real local
  models, run the full 120-query set through an LLM, download models, or score
  recommendations from a developer's live device state.
- A backend application-level recommendation pipeline translates a raw user
  query into either explained ranked recommendations, an unknown-intent result,
  or a known-intent/no-local-candidates result. The visible `CommandPalette`
  submits its primary natural-language input to this pipeline through the typed
  frontend service layer.

## 8.1 Evaluation Data Boundaries

Evaluation datasets and fixtures are test/evaluation artifacts only.

They are not:

- runtime knowledge;
- production prompt examples;
- keyword rules;
- capability-discovery sources;
- runtime capabilities or embeddings;
- detected-application data;
- recommendation evidence.

Removing evaluation fixtures from a production build must not change normal
runtime recommendation knowledge or recommendation behavior. Runtime capability
knowledge comes from seeded/reference catalog data, detected device state,
source-aware evidence, backend-validated dynamic capabilities, and persisted
embeddings, not from evaluation datasets.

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
  for it, the resolver returns an empty list. This feeds the pipeline's
  current `noCandidates` state and is not an error.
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
- `local_ai_documentation` evidence currently contributes through its persisted
  evidence confidence and provenance. It does not receive a special
  method-quality bonus until that quality tier is explicitly evaluated.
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
Keyword Intent Engine
      |
      v
Accepted seeded capability?
      | yes                         | no
      v                             v
Keyword fast path        Semantic Capability Retrieval
      |                             |
      |                             v
      |                   Clear semantic result
      |                             |
      |                             v
      |                   Optional Qwen shortlist resolver
      |                             |
      +-------------+---------------+
                    |
                    v
          Capability / UnknownIntent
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
- The active intent stage is hybrid routing. The pipeline normalizes the query,
  builds the Keyword Engine from seeded capability IDs and seeded
  `capability_examples`, and accepts an immediate `keywordFastPath` only for a
  valid seeded capability.
- The semantic stage runs only after the Keyword Engine cannot resolve the
  query. It reads the full canonical `capabilities` table, ensures
  missing/stale capability embeddings only when semantic search is actually
  needed, embeds the normalized query, retrieves a top-five shortlist from
  SQLite-stored vectors, and accepts only a relevant capability.
- The keyword baseline remains limited to the seeded MVP ontology and is not
  expanded from dynamically discovered documentation. Discovered capabilities
  remain reachable through semantic retrieval after a keyword miss.
- Ambiguous semantic shortlists may be resolved by Qwen3 1.7B. The resolver
  receives only the user query plus retrieved capability IDs/names/descriptions
  and may return one shortlist ID or `null`.
- The production pipeline does not load
  `evaluation/intent-dataset/queries.json`; that dataset remains test/evaluation
  data only.
- The pipeline boundary is intentionally independent from a specific provider.
  Ollama HTTP calls live in `OllamaProvider`; the Candidate Resolver, Ranking
  Engine, and Explanation Generator consume only validated capability IDs and do
  not know which intent provider produced them.
- Output is `RecommendationPipelineResult`, containing the original query,
  normalized query text, detected query language, normalized tokens, full
  `IntentClassification`, optional matched capability context, status,
  candidate count, and explained ranked recommendations.
- Result status values are explicit:
  `recommendations`, `unknownIntent`, `noCandidates`, and
  `semanticUnavailable`.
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
  search the web, fabricate recommendations, or rerun semantic intent
  resolution to reinterpret the query.
- `semanticUnavailable` is a normal recoverable outcome after the Keyword Engine
  cannot resolve a query and optional semantic retrieval or shortlist
  resolution cannot run. It does not mean the task was proven unsupported. It
  returns no capability, no candidates, and no recommendations; seeded keyword
  fast-path queries remain usable without Local AI.
- Infrastructure/domain failures still use structured IPC errors through the
  existing command error model. Unknown intent, no candidates, and recoverable
  semantic unavailability are not thrown as application exceptions.
- `get_recommendations_for_query` is the typed read-only Tauri command for the
  complete flow. It does not expose internal database operations, launch tools,
  search the web, install software, store query history, or learn user
  preferences. Local AI, when ready, is limited to the local Ollama provider,
  semantic retrieval, bounded extraction, and shortlist resolution.
- `src/services/tauri.ts` exposes a typed `getRecommendationsForQuery` wrapper,
  and `src/types/ipc.ts` contains the corresponding TypeScript result models.
- The visible `CommandPalette` displays the full pipeline result states:
  loading, recommendations, unknown intent, no candidates, recoverable semantic
  unavailability, and infrastructure errors. Backend-generated explanation
  reasons are rendered directly; React does not generate recommendation prose.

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

- Runtime frontend displays backend-generated recommendation reasons in the
  recommendation item UI.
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
version `9`.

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
- `origin TEXT NOT NULL DEFAULT 'seeded'`
- `created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP`
- `updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP`

Constraints:

- Check: `origin` is one of `seeded` or `discovered`.

Responsibility:

- Stores canonical platform-independent capabilities.
- Keeps the original seeded MVP capabilities stable while allowing
  backend-generated discovered capabilities to be added after source-backed
  analysis.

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

### `document_chunks`

Columns:

- `id TEXT PRIMARY KEY`
- `documentation_source_id TEXT NOT NULL`
- `detected_application_id TEXT NOT NULL`
- `chunk_index INTEGER NOT NULL`
- `text TEXT NOT NULL`
- `text_hash TEXT NOT NULL`
- `parser_version TEXT NOT NULL`
- `chunker_version TEXT NOT NULL`
- `created_at TEXT NOT NULL`

Constraints and indexes:

- Unique:
  `(documentation_source_id, parser_version, chunker_version, chunk_index)`.
- Foreign key: `documentation_source_id` references `documentation_sources(id)`
  with cascade delete.
- Foreign key: `detected_application_id` references
  `detected_applications(id)` with cascade delete.
- Index: `idx_document_chunks_documentation_source_id`.
- Index: `idx_document_chunks_detected_application_id`.

Responsibility:

- Stores deterministic normalized chunks parsed from local documentation
  sources.
- Keeps parser/chunker versions and text hashes so unchanged chunks can be
  reused and changed chunks can be reprocessed.

### `document_chunk_embeddings`

Columns:

- `document_chunk_id TEXT NOT NULL`
- `embedding_model TEXT NOT NULL`
- `model_version TEXT NOT NULL`
- `embedding TEXT NOT NULL`
- `source_text_hash TEXT NOT NULL`
- `updated_at TEXT NOT NULL`

Constraints and indexes:

- Primary key: `(document_chunk_id, embedding_model, model_version)`.
- Foreign key: `document_chunk_id` references `document_chunks(id)` with
  cascade delete.
- Index: `idx_document_chunk_embeddings_model`.

Responsibility:

- Stores SQLite-local document chunk embeddings as JSON vectors.
- Supports chunk retrieval for capability discovery and future grounded
  walkthroughs.
- Reuses embeddings when chunk text hash and embedding model/tag are unchanged.
- Does not use an external vector database.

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
- Supports curated evidence, deterministic metadata/documentation rules, and
  local-AI documentation extraction through the `inference_method` field.

### `capability_embeddings`

Columns:

- `capability_id TEXT NOT NULL`
- `embedding_model TEXT NOT NULL`
- `model_version TEXT NOT NULL`
- `embedding TEXT NOT NULL`
- `source_text_hash TEXT NOT NULL`
- `updated_at TEXT NOT NULL`

Constraints and indexes:

- Primary key: `(capability_id, embedding_model, model_version)`.
- Foreign key: `capability_id` references `capabilities(id)` with cascade
  delete.
- Index: `idx_capability_embeddings_model`.

Responsibility:

- Stores SQLite-local capability embeddings as JSON vectors for the small MVP
  catalog.
- Caches embeddings for canonical capability name plus description.
- Rebuilds only when canonical text hash or embedding model/tag changes.
- Does not use an external vector database or embed the 120-query evaluation
  dataset.

### `documentation_analysis_state`

Columns:

- `documentation_source_id TEXT PRIMARY KEY`
- `detected_application_id TEXT NOT NULL`
- `source_content_hash TEXT NOT NULL`
- `extraction_model TEXT NOT NULL`
- `embedding_model TEXT NOT NULL`
- `status TEXT NOT NULL`
- `error TEXT`
- `analyzed_at TEXT NOT NULL`
- `proposal_count INTEGER NOT NULL`
- `evidence_count INTEGER NOT NULL`

Constraints and indexes:

- Check: `status` is one of `succeeded`, `failed`, or `skipped`.
- Foreign key: `documentation_source_id` references `documentation_sources(id)`
  with cascade delete.
- Foreign key: `detected_application_id` references `detected_applications(id)`
  with cascade delete.
- Index: `idx_documentation_analysis_detected_application_id`.

Responsibility:

- Tracks incremental local-AI capability analysis for each documentation source.
- Allows unchanged sources with the same model/tag pair to be skipped.
- Records extraction errors without deleting previously accepted
  `capability_evidence`.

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
- Lets diagnostics report the latest successful inventory reconciliation marker
  and scanner version. It no longer suppresses bounded startup inventory
  discovery.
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
- The selected embedding model is currently a code-level MVP choice rather than
  a user-selectable persisted setting.
- Does not store query history, feedback history, or model artifacts.

### Tables added in week 5

Schema version is 12. The following tables are not described in the
per-table sections above.

`capability_io` — typed input/output edges for a capability, collected from an
Automator action's `AMAccepts` / `AMProvides`. Columns: `capability_id`,
`direction` (`accepts` | `provides`), `uti_type`. 49 distinct UTI types were
observed across 227 actions on the reference machine. These edges turn the flat
capability list into a typed graph: an action producing `public.image` can be
chained to one consuming it.

`capability_localizations` — one row per capability per additional locale,
holding the localized name and description. Populated from the OS's own
`InfoPlist.loctable`, not from a translation step. The locale collected is the
one the OS reports at runtime, plus English as canonical.

`capabilities` gained `source_application` (from `AMApplication`) and `category`
(from `AMCategory`), and `origin` gained the value `automator` alongside
`seeded` and `discovered`.

`document_chunks_fts`, `application_metadata_fts`, `capabilities_fts` — SQLite
FTS5 virtual tables providing lexical retrieval, kept in sync by triggers and
backfilled for pre-existing rows. All three are standalone rather than
external-content tables: `document_chunks.id` is `TEXT`, and relying on the
implicit rowid is unsafe because `VACUUM` may renumber it for any table without
a declared `INTEGER PRIMARY KEY`, silently desynchronizing the index.
`capabilities_fts` spans three source tables (`capabilities`,
`capability_localizations`, `capability_examples`), so its rows are keyed by a
synthetic `fts_row_id`.

A note on migrating a `CHECK` constraint in SQLite: widening
`capabilities.origin` requires the documented 12-step table rebuild. Renaming
the old table out of the way first is unsafe — SQLite rewrites every other
table's foreign-key reference to follow the rename, then orphans them when the
renamed table is dropped. Build the replacement table first and rename it into
place.

Current seed data (legacy — see `AGENTS.md` §26.2; do not extend):

- 12 capabilities.
- 20 curated applications.
- 31 application-capability mappings.
- 24 capability examples: 12 English and 12 Ukrainian.
- 12 short application instructions.
- 0 seeded detected applications.
- 0 seeded application metadata records.
- 0 seeded documentation source records.
- 0 seeded capability evidence records.
- 0 seeded capability embeddings.
- 0 seeded documentation-analysis state records.
- 0 seeded application settings.

Current runtime database location:

- The database file is created in the Tauri application data directory.
- The current macOS development path is
  `/Users/andriipichkorskiy/Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3`.

## 15. Future SQLite Notes

The metadata/documentation/evidence persistence tables and the minimal dynamic
capability/embedding tables are now implemented. Future schema work may still
add richer application aliases, proposal review queues, structured capability
aliases, calibrated embedding metadata, or job history if requirements need
them. Query history and feedback storage remain intentionally out of scope for
the current MVP foundation.

## 16. Current vs Planned Implementation Status

| Component                                | Status                                          |
| ---------------------------------------- | ----------------------------------------------- |
| React command-palette UI                 | Implemented with diagnostic scan panel          |
| Reusable MVP UI components/states        | Implemented                                     |
| Frontend Tauri service layer             | Implemented                                     |
| Tauri IPC                                | Implemented                                     |
| Rust backend structure                   | Implemented                                     |
| SQLite initialization                    | Implemented                                     |
| SQLite migrations                        | Implemented                                     |
| Repository layer                         | Implemented                                     |
| Curated capability/application seed      | Implemented                                     |
| Database-backed catalog/test access      | Implemented                                     |
| Database-backed main CommandPalette flow | Implemented for recommendations + diagnostics   |
| Diagnostic scan-results view             | Implemented                                     |
| Product Device Knowledge status          | Implemented in CommandPalette                   |
| Device Knowledge status diagnostics      | Implemented                                     |
| SQLite scan state                        | Implemented as reconciliation marker/diagnostic |
| Device Knowledge refresh                 | Implemented with incremental reconciliation     |
| Incremental application reconciliation   | Implemented for startup and manual Rescan       |
| Platform adapter abstraction             | Implemented                                     |
| macOS adapter module                     | Implemented with application scanning           |
| Windows adapter module                   | Implemented with registry scanning              |
| Linux adapter module                     | Implemented with `.desktop` scanning            |
| Real Windows/Linux discovery behavior    | Basic implementation                            |
| Real macOS application scanner           | Implemented                                     |
| System-tool scanner                      | Planned                                         |
| Application normalization/catalog match  | Implemented deterministic matching              |
| Metadata collection                      | Implemented for macOS local bundles             |
| Documentation discovery                  | Implemented for bounded macOS local docs        |
| Capability evidence table/model          | Implemented schema and repository API           |
| Deterministic capability resolver        | Implemented                                     |
| Dynamic capability catalog               | Implemented with seeded/discovered origins      |
| Local-AI capability extraction           | Implemented as auto enrichment + diagnostics    |
| Capability embedding cache               | Implemented in SQLite                           |
| Query normalization                      | Implemented                                     |
| Keyword intent baseline                  | Implemented                                     |
| Semantic intent retrieval                | Implemented as keyword-miss fallback            |
| Hybrid intent routing                    | Implemented with seeded keyword fast path       |
| Lightweight local model                  | Implemented with Ollama provider                |
| Legacy closed-set local intent           | Test/evaluation only                            |
| Candidate resolver                       | Implemented                                     |
| Deterministic ranking                    | Implemented                                     |
| Recommendation explanation generation    | Implemented in backend/IPC pipeline             |
| End-to-end recommendation pipeline       | Implemented in backend/IPC                      |
| Application launcher                     | Planned                                         |
| Screen capture/OCR                       | Planned                                         |

## Current Repository Modules

Frontend:

- `src/App.tsx`: root shell and development-only IPC status badge.
- `src/features/command-palette/CommandPalette.tsx`: compact UI shell whose
  primary task input calls the real recommendation pipeline, shows the
  product-facing Device Knowledge/Local AI readiness strip near the search
  input, and keeps diagnostics as a secondary surface.
- `src/features/diagnostics/DeviceKnowledgeStatusBar.tsx`: compact
  product-facing Device Knowledge readiness presentation for scanning,
  collection, background documentation analysis, ready, partial/degraded Local
  AI, and update-error states. It does not block task input and its Local AI
  setup action moves focus to the existing Local model status/setup panel.
- `src/features/diagnostics/ScanDiagnosticsPanel.tsx`: compact diagnostic view
  for real persisted device-analysis results and backend-owned Device Knowledge
  status. It receives shared diagnostics state/actions from the command palette
  instead of starting its own scan or polling loop.
- `src/features/diagnostics/useDeviceAnalysisDiagnostics.ts`: shared frontend
  state owner for startup `ensure_device_analysis`, manual Rescan, explicit
  Analyze docs, bounded active polling, and product/diagnostic presentation
  state.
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
- `src/services/tauri.ts`: typed Tauri IPC wrappers.
- `src/services/ipcSmokeCheck.ts`: development-only IPC smoke check.
- `src/types`: frontend IPC types shared by the service layer and UI.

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
- `src-tauri/src/local_ai.rs`: runtime Local AI provider boundary, Ollama
  provider, evaluated model list, selected-model status/persistence helpers,
  structured generation helpers, and embedding API access.
- `src-tauri/src/capability_discovery/`: dynamic capability discovery module
  family for bounded document analysis, targeted application-source analysis,
  proposal canonicalization, embedding persistence, semantic capability
  retrieval, prompt construction, provider wrappers, and shared discovery types.
- `src-tauri/src/application_evidence_collection.rs`: service that collects
  metadata and local documentation for persisted detected applications. It can
  stage collected evidence in memory so device-analysis can replace per-app
  derived state transactionally after collection succeeds.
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
  keyword-fast-path-with-semantic-fallback intent stage, resolves detected local
  candidates, ranks them, generates structured explanations, and returns an
  explicit structured pipeline status.
- `src-tauri/tests/evaluation/evaluation_methodology.rs`: test-only validation for
  evaluation fixture schemas, metric formulas, small keyword smoke coverage,
  and frozen recommendation scenarios. It is compiled only for Rust tests and
  does not affect runtime behavior.
- `src-tauri/tests/evaluation/intent_engine_comparison.rs`: test-only comparison harness for
  the Keyword Engine and current semantic/local production intent path. Normal
  tests validate schemas/metrics with deterministic data; the real Ollama
  comparison is an ignored explicit runner that writes
  `evaluation/results/intent-engine-comparison-*/` and
  `docs/research/intent-engine-comparison.md`.
- `src-tauri/src/device_analysis.rs`: orchestration for bounded inventory
  discovery, incremental application reconciliation,
  metadata/documentation collection for affected applications, deterministic
  capability resolution, scan-state updates, manual force refresh, and
  scheduling targeted non-blocking Local AI enrichment after a valid base
  analysis. It also owns a small process-local phase marker for active startup
  or manual scans so the frontend can distinguish application scanning from
  local knowledge collection without persisting job history.
- `src-tauri/src/device_knowledge.rs`: shared bounded Local AI Device Knowledge
  enrichment service and backend-owned enrichment status source. It wraps the
  existing dynamic capability-analysis pipeline, drains pending/stale
  documentation sources in bounded batches, preserves
  `documentation_analysis_state` idempotency, tracks
  scheduled/running/ready/degraded/failed/cancelled execution state in process
  memory, handles backend-owned Stop/Continue cancellation, and uses a small
  process-local guard to avoid duplicate automatic/manual enrichment runs for
  the same platform.
- `src-tauri/src/detected_application_sync.rs`: owns deterministic application
  reconciliation comparison. It converts scanner output through catalog
  matching, classifies persisted/current applications as unchanged, new,
  updated, or removed, preserves stable detected IDs, applies detected
  application upserts/pruning, and exposes persisted state reads.
- `src-tauri/src/scan_diagnostics.rs`: aggregates persisted scan diagnostics
  cache state, the active runtime device-analysis phase, inventory
  reconciliation counts, and Device Knowledge status for the frontend without
  duplicating domain joins in React.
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
  summary, inventory reconciliation counts for the most recent returned
  ensure/rescan when available, scan warning summary for a fresh run when
  available, scan cache state, and Device Knowledge/enrichment status without
  triggering a scan.
- `ensure_device_analysis`: runs bounded current-platform inventory discovery,
  reconciles it against SQLite, processes only new/safely updated applications,
  prunes removed applications after successful inventory, and returns
  diagnostics. After a valid base analysis response, it schedules bounded Local
  AI Device Knowledge enrichment in the background only for new/updated
  applications with persisted documentation sources.
- `force_device_analysis_rescan`: forces current inventory discovery and uses
  the same reconciliation pipeline. This is the manual Rescan path; unchanged
  applications reuse persisted Device Knowledge and do not trigger full
  metadata/docs/evidence/Local-AI rebuilds. The returned diagnostics expose the
  same enrichment/completeness status model.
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
  normalizes it, runs the Keyword Intent Engine first for accepted seeded
  capabilities, uses semantic retrieval and optional Qwen shortlist resolution
  only after a keyword miss, resolves detected local candidates, ranks them,
  generates deterministic structured explanation reasons, and returns a
  structured `RecommendationPipelineResult`. Unknown intent and known intent
  with no local candidates are explicit non-error result statuses and do not
  fabricate recommendation explanations.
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
- `pull_local_embedding_model`: explicitly pulls the recommended embedding
  model through the Ollama provider API after user action. It is not called
  during application startup.
- `analyze_dynamic_capabilities`: runs the same bounded Local AI Device
  Knowledge enrichment service explicitly for diagnostics/development. It reads
  persisted documentation sources and bounded metadata summaries, validates
  accepted proposals in the backend, writes accepted `capability_evidence`, and
  updates `documentation_analysis_state`. A small backend guard prevents it from
  duplicating an automatic enrichment run already active for the same platform,
  and the manual action updates the same enrichment status model as the
  automatic path.
- `stop_local_ai_enrichment`: requests backend-owned cancellation of the active
  scheduled/running Local AI Device Knowledge enrichment for the current
  platform, wakes any waiter on the shared Local AI inference gate, and returns
  refreshed scan diagnostics with the same Device Knowledge status model. It
  does not delete evidence, reset SQLite, mark untouched sources failed, or kill
  Ollama.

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
- Backend-owned Device Knowledge status, including Device Knowledge
  completeness (`ready`, `indexing`, or `partial`), Local AI enrichment
  execution state (`scheduled`, `running`, `ready`, `degraded`, `failed`, or
  `cancelled`), a bounded safe reason, and the most recent enrichment summary
  where available.
- Process-local device-analysis phase diagnostics for the active startup or
  manual scan (`idle`, `scanningApplications`, `collectingKnowledge`, or
  `failed`). This is a UI observability signal only; it is not persisted and is
  not a second scan cache or job-history system.
- Scan cache state from SQLite, including latest successful scan timestamp,
  scanner version, current cache version, cache status, and refresh interval.
  This state is now a marker for latest successful inventory reconciliation; it
  does not let startup skip bounded inventory discovery.
- Inventory reconciliation diagnostics for the current ensure/rescan response:
  unchanged, new, updated, and removed application counts. React displays these
  counts but does not compare inventories or access SQLite.
- Persisted local application metadata and documentation sources collected for
  detected macOS applications; these support deterministic documentation rules
  and bounded automatic or explicit Local AI capability analysis.
- Persisted deterministic capability evidence from curated mappings and
  conservative local evidence rules, plus backend-validated Local AI
  documentation evidence when automatic enrichment or the explicit diagnostic
  action has accepted source-grounded proposals.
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
- Query-path Local AI prompts receive only query text, normalized query data,
  detected query language, and retrieved/supported capability records from the
  catalog. They do not receive detected applications, application paths,
  metadata, documentation/evidence rows, candidate lists, ranking factors,
  launch targets, or other device-analysis details.
- Documentation-extraction Local AI prompts receive only bounded source-aware
  documentation and metadata summaries for automatic enrichment or explicit
  diagnostic analysis.

There is no second hardcoded backend catalog or recommendation fixture in the
runtime React UI.
