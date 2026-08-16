# Local Tool Recommender — Development Instructions

## 1. Purpose of This File

`AGENTS.md` defines stable project-wide development constraints, architectural invariants, safety boundaries, and engineering conventions for the Local Tool Recommender project.

This file is intentionally long-lived.

Do not update `AGENTS.md` for ordinary feature implementation, weekly progress, or implementation-status changes.

Update `AGENTS.md` only when a task explicitly changes a long-lived project rule, architectural invariant, engineering convention, or MVP boundary.

Current implementation status, module details, data-flow status, schema details, and implemented-vs-planned components belong in:

```text
docs/architecture.md
```

For coding tasks:

1. read `AGENTS.md`;
2. read `docs/architecture.md`;
3. inspect the current implementation relevant to the task;
4. treat the repository as the source of truth;
5. implement only the requested scope.

---

## 2. Project

**Working name:** Local Tool Recommender

This is a master's Software Engineering project.

The application is a cross-platform desktop tool that helps a user find an appropriate local or system tool for a task described in natural language.

Example:

> "How can I compress a video?"

The product should help the user move from a natural-language task to an explainable recommendation based on tools that are actually available on the current device.

The project is primarily an engineering project.

Prioritize:

- explicit architecture;
- domain modelling;
- platform abstraction;
- local/private processing;
- testable business logic;
- evidence-based capability discovery;
- explainable deterministic recommendation logic;
- a simple, focused user experience.

Do not prioritize visual complexity over engineering value.

---

## 3. Stable Product Flow

The target recommendation flow is:

```text
Natural-language query
        ↓
Query normalization
        ↓
Keyword Fast Path for seeded/reference capabilities
        ↓
keyword miss?
   ┌────┴────┐
  no         yes
  ↓           ↓
Capability   Semantic retrieval over canonical capabilities
              ↓
        optional Local AI shortlist resolution
              ↓
           Capability
              ↓
        Candidate Resolver
              ↓
Detected local applications / system tools
              ↓
       Capability evidence
              ↓
      Deterministic ranking
              ↓
   Explainable recommendations
              ↓
      Launch tool / show instruction
```

The device-analysis and Device Knowledge side is:

```text
Platform Adapter
        ↓
Application Scanner
        ↓
Detected Applications
        ↓
Metadata / Local Documentation Collectors
        ↓
Deterministic Evidence Interpretation
        +
Bounded Local AI Documentation Analysis
        ↓
Backend Validation / Canonicalization
        ↓
Capability Evidence + Capability Embeddings
        ↓
Device Knowledge in SQLite
```

`Device Knowledge` is the persisted device-specific knowledge used by the recommendation system. It is an architectural/product concept over the existing persistence model, not a separate parallel database.

Full dynamic capability discovery and semantic coverage require Local AI. The seeded/reference Keyword Fast Path must remain usable without Local AI so the application can operate in a degraded mode.

These pipelines are related but must remain modular.

Intent detection must not become application discovery.

Application discovery must not become recommendation ranking.

Local AI must not become the source of truth for application functionality.

Ranking must not be delegated to an LLM.

---

## 4. Core Architectural Invariants

### 4.1 Capabilities are platform-independent

Capabilities describe **what the user wants to achieve**, not which application or operating system should be used.

Examples:

```text
screen.capture
screen.record
image.ocr
image.resize
image.convert
video.compress
video.convert
pdf.merge
pdf.split
files.batch_rename
files.archive
system.info
```

The actual supported capability catalog in the repository/database is the source of truth.

Do not create arbitrary capability IDs at runtime.

Adding or changing capability groups requires an explicit task.

The seeded MVP capability subset is not the complete device capability universe.
Seeded capabilities are reference ontology anchors, Keyword Fast Path coverage,
and regression/evaluation fixtures. Evidence-backed discovered capabilities may
extend the canonical device capability catalog through backend-owned validation,
canonicalization, deduplication, and persistent IDs.

### 4.2 Installed tools and catalog knowledge are different concepts

Keep these concepts separate:

```text
Curated application catalog
Detected applications
Capability evidence
```

A curated application entry does not mean that the application is installed.

A detected application does not automatically have known capabilities.

A capability relationship must be supported by evidence.

### 4.3 Recommendation candidates must be local and real

Candidate resolution may return only applications or system tools that are actually available on the current device.

Do not recommend a non-installed application as if it were locally available.

External software suggestions, installation recommendations, or web discovery require explicit product scope.

### 4.4 Ranking is deterministic

The MVP ranking engine must use explicit deterministic criteria.

An LLM must not directly determine final ranking order or final scores.

Ranking inputs may include, where the current architecture provides them:

- capability relevance;
- evidence strength/confidence;
- inference method;
- local availability;
- system/native status;
- privacy/offline characteristics;
- cost/free status;
- launch availability;
- task simplicity;
- other explicit repository-defined factors.

The ranking formula may evolve, but it must remain explainable and testable.

### 4.5 Recommendations must be explainable

Do not return only a numeric score.

A recommendation should be able to explain why the tool was selected using real data, for example:

- installed on the current device;
- confirmed capability evidence;
- stronger evidence than alternatives;
- system/native tool;
- local/offline operation;
- highest deterministic ranking among available candidates.

Explanations must be derived from actual ranking/evidence factors, not invented by an LLM.

---

## 5. Intent Detection

Intent detection maps a normalized user query to one of the supported capability IDs.

The intent layer must remain independent from application ranking.

Conceptually:

```text
Normalized query
        ↓
Intent detector
        ↓
Structured capability result
```

A structured result should use existing capability IDs only.

Example:

```json
{
  "capabilityId": "video.compress",
  "confidence": 0.92,
  "alternatives": ["video.convert"]
}
```

Exact result types should follow the current repository design.

---

## 6. Keyword Fast Path and Local AI

The project uses a hybrid intent and capability-discovery strategy.

### 6.1 Keyword Fast Path

The keyword/rule engine is a long-lived part of the architecture.

It should remain available as:

- the deterministic fast path for seeded/reference capabilities;
- a model-free path for known MVP tasks;
- a degraded-mode path when Local AI is unavailable;
- a regression/evaluation baseline.

The Keyword Engine must remain deterministic and testable.

Dynamically discovered capabilities must not be added automatically to keyword rules. Discovered capabilities remain reachable through semantic retrieval.

A keyword miss does not automatically mean that the task is unsupported. It means the seeded/reference capability subset did not resolve the query, so semantic retrieval may still find an existing discovered capability or an uncovered paraphrase.

### 6.2 Local AI

Local AI is required for **full dynamic capability discovery and semantic coverage**.

It must not be described merely as an optional enhancement to those functions.

Local AI may be used for:

- bounded interpretation of persisted local documentation and metadata;
- structured capability proposals grounded in supplied local sources;
- generation of embeddings through the configured local embedding provider;
- semantic comparison between a user query and existing canonical capabilities;
- bounded resolution of an ambiguous semantic shortlist.

Local AI is not required for every application function. Seeded/reference Keyword Fast Path queries must remain usable without it.

When Local AI or its configured local runtime such as Ollama is unavailable, the application may operate in a **degraded mode**:

- seeded/reference Keyword Fast Path queries remain usable;
- valid persisted Device Knowledge and deterministic evidence may still be used;
- dynamic documentation analysis may be unavailable or incomplete;
- semantic coverage may be unavailable or incomplete;
- the UI/system state should represent Device Knowledge as partial/degraded rather than claiming that the device has been fully analyzed.

Local AI must not:

- invent installed applications;
- create authoritative persistent capability IDs;
- assume that an application supports a capability without source evidence;
- directly persist unvalidated application-capability relationships;
- directly rank applications;
- determine final ranking scores or ordering;
- directly launch applications;
- generate or execute arbitrary shell commands;
- perform autonomous actions;
- become a mandatory cloud dependency;
- become the source of truth for OS/application functionality.

Local-AI output is a proposal or semantic signal only.

Backend/domain code remains responsible for:

- validating source identifiers and source availability;
- capability canonicalization and deduplication;
- persistent capability IDs;
- capability-evidence persistence;
- candidate eligibility;
- deterministic ranking;
- recommendation explanations.

All Local-AI output must be validated before it enters authoritative domain state.

The exact local model/runtime must be selected through explicit benchmarking or a dedicated task.

Do not introduce a large local LLM without an explicit project decision.

Do not silently install Ollama, pull models, or require network/cloud AI for the core MVP.

---

## 7. Query Normalization

Query normalization should be deterministic and testable.

Typical normalization may include:

- trimming;
- whitespace normalization;
- safe case normalization;
- Unicode-safe text handling;
- other clearly justified preprocessing.

Normalization must not silently invent user intent.

Do not mix normalization with ranking or application discovery.

---

## 8. Unknown Intent, No-Candidate, and Semantic-Unavailable States

The product must distinguish different non-success outcomes.

### Unknown intent

The system cannot reliably map the query to a supported canonical capability.

Behavior:

- do not invent a capability;
- do not run candidate ranking;
- return an explicit unknown state;
- the UI may ask the user to rephrase or show supported examples.

### Known intent, no local candidates

The system recognizes the capability but cannot find a suitable locally available tool with sufficient persisted evidence.

Behavior:

- keep the recognized capability;
- return an explicit no-candidate state;
- do not substitute an uninstalled application;
- do not fabricate a recommendation.

### Semantic unavailable

The Keyword Fast Path could not resolve the query and the semantic/Local-AI path cannot complete because required local semantic infrastructure is unavailable.

Behavior:

- do not convert this automatically into `unknownIntent`;
- do not invent a capability;
- do not fabricate candidates;
- preserve the fact that the failure is infrastructure/availability-related;
- seeded/reference Keyword Fast Path queries remain usable.

These states are not interchangeable.

Exact result types and field names should follow the current repository implementation.

---

## 9. Application Knowledge Model

### 9.1 Curated application catalog

The curated catalog stores reference knowledge about known tools.

Typical information may include:

- canonical name;
- platform;
- stable identifier where available;
- system-tool status;
- known capability relationships;
- known instructions.

The curated catalog is not installation state.

### 9.2 Detected applications

Detected applications represent tools actually discovered on the current device.

Typical properties may include:

- name;
- platform;
- identifier;
- version;
- path/source reference;
- structured launch target where available;
- catalog match reference;
- scan timestamp/state.

Do not seed detected applications with fake installed applications.

### 9.3 Capability evidence

Capability evidence supports a relationship:

```text
detected application → capability
```

Evidence may come from:

- curated application-capability mappings;
- application metadata;
- local documentation;
- deterministic rules;
- backend-validated Local-AI interpretation of explicit local sources;
- other explicit evidence sources defined by the architecture.

The system should prefer stronger evidence over weaker inference.

Evidence must retain provenance.

### 9.4 Device Knowledge

`Device Knowledge` is the persisted device-specific knowledge used to support recommendation and semantic retrieval.

Conceptually it includes relevant persisted state for:

- detected applications;
- application metadata;
- local documentation sources;
- parsed local document chunks;
- local document chunk embeddings;
- capability evidence;
- the canonical capability catalog, including seeded/reference and discovered capabilities;
- capability embeddings;
- documentation-analysis state.

`Device Knowledge` is an architectural/product concept over the existing repository and SQLite persistence model.

Do not create a second parallel knowledge database or duplicate schema merely to represent this concept.

Keep these concepts distinct:

```text
Curated/reference catalog
Detected device state
Capability evidence
Device Knowledge
```

A reference catalog entry is not proof of installation.

A detected application is not proof of a capability.

A Local-AI proposal is not authoritative Device Knowledge until backend validation and evidence persistence are complete.

### 9.5 Document Knowledge Index

Device Knowledge includes a platform-neutral Document Knowledge Index over local
documentation sources.

Conceptually:

```text
documentation_sources
        ↓
document_chunks
        ↓
document_chunk_embeddings
```

Platform adapters and collectors own platform-specific discovery and source
resolution, such as macOS Help Books or future Windows/Linux local
documentation sources. After a local source is resolved, generic parsing,
normalization, deterministic chunking, SQLite persistence, chunk embedding, and
capability-processing logic should be shared.

Do not use a documentation title, Help Book folder name, application name, or
vector similarity alone as capability truth. Raw document retrieval only says a
chunk is relevant; a capability relationship still requires validated,
provenance-backed evidence.

Capability evidence derived from documents must be traceable to the detected
application, documentation source, and relevant chunk where practical.

The same Document Knowledge Index is intended to support later grounded
walkthrough/instruction generation, but walkthrough UI, autonomous actions, OCR,
and clicking remain outside the MVP unless explicitly added.

---

## 10. Evidence-Driven Capability Discovery

Capability discovery must remain evidence-based and source-aware.

Preferred pipeline:

```text
Detected Application
        ↓
Collected metadata / local documentation
        ↓
Deterministic evidence interpretation
        +
Bounded Local AI source interpretation
        ↓
Backend validation / canonicalization
        ↓
Capability Evidence
        ↓
Canonical capability / embeddings where required
```

Full dynamic capability discovery requires Local AI, but Local AI is not itself the source of truth.

Local AI may propose semantics from bounded persisted sources. Backend/domain code must validate the source, decide whether the proposal maps to an existing capability or a new backend-owned discovered capability, assign authoritative IDs, and persist accepted evidence.

Do not infer a capability from the application name alone.

Do not assume that support for a file type proves a specific operation.

For example:

```text
supports PDF
```

does **not** automatically imply:

```text
pdf.merge
pdf.split
```

Likewise:

```text
supports JPEG
```

does not automatically imply:

```text
image.resize
image.convert
```

False positives are more harmful than conservative unmatched results.

Prefer no inferred capability over weak unsupported inference.

Do not create or persist capability relationships from Local-AI output without source provenance and backend validation.

Do not create an alternate parallel evidence system for dynamically discovered capabilities.

---

## 11. Evidence Provenance

Every inferred capability should preserve enough information to explain its origin.

Conceptually:

```text
detected_application_id
capability_id
source_type
source_ref
evidence_text
confidence
inference_method
created_at
```

Use the actual schema/models in the repository.

Common inference methods may include:

```text
curated
metadata_rule
documentation_rule
local_ai_documentation
```

Do not invent alternate parallel evidence systems unless explicitly required.

Confidence must have documented deterministic semantics.

Do not present deterministic confidence as a statistically calibrated probability unless it truly is one.

---

## 12. Candidate Resolver

Candidate resolution is a separate domain stage.

Input:

```text
capability_id
```

Output:

```text
locally available applications / system tools
with supporting capability evidence
```

Rules:

- candidates must be actually detected/available;
- candidates must reference existing supported capabilities;
- candidates should preserve evidence needed by ranking;
- unknown/unmatched applications may still become candidates if strong evidence exists;
- candidate resolution does not determine final ranking order;
- candidate resolution must not use fuzzy name guessing;
- candidate resolution must not use LLM-generated application facts.

The resolver should return an empty set when there are no valid local candidates.

---

## 13. Platform Architecture

Operating-system-specific behavior must stay behind platform boundaries.

Conceptually:

```text
Domain / Application Logic
        ↓
Platform Interfaces
        ↓
┌──────────────┬─────────────────┬───────────────┐
│ macOS Adapter│ Windows Adapter │ Linux Adapter │
└──────────────┴─────────────────┴───────────────┘
```

Platform-dependent behavior includes:

- operating-system information;
- application scanning;
- application metadata collection;
- documentation discovery;
- system-tool discovery;
- launching;
- permissions;
- screen capture;
- OS-specific identifiers and paths.

Do not put platform detection directly inside React components.

Do not put macOS/Windows/Linux-specific filesystem or registry logic inside generic domain modules.

Platform differences should be represented through explicit adapters/types rather than scattered conditional logic.

macOS is the primary MVP implementation platform.

Windows and Ubuntu/Linux may provide reduced data or explicitly unsupported operations where full parity is not required.

Do not claim feature parity unless it is actually implemented and tested.

---

## 14. Application Discovery Safety

Application scanning must be bounded and predictable.

Do not scan the entire filesystem without an explicit requirement.

Do not execute arbitrary shell/PowerShell commands for application discovery when structured platform APIs/files are available.

External device data is untrusted.

Runtime scanner paths must handle:

- inaccessible directories;
- missing directories;
- malformed application entries;
- invalid metadata;
- stale paths;
- applications removed during scanning;
- partial optional data;
- unsupported platforms.

Expected external-data failures must not cause application panics.

Recoverable item/location problems should generally:

```text
skip or partially process affected item
→ report a bounded warning if useful
→ continue scan
```

Fatal platform/backend failures should return structured errors.

---

## 15. Scan Cache and Device Knowledge Lifecycle

SQLite is the persistent source of device-analysis and Device Knowledge state.

Do not add an unnecessary second in-memory device-analysis cache unless there is a demonstrated need.

Cache, reconciliation, and indexing policy should remain owned by Rust/application logic, not React.

### 15.1 First-run lifecycle

The target first-run lifecycle is:

```text
First application run
        ↓
Initialize SQLite / seed reference data
        ↓
Discover installed applications
        ↓
Persist detected applications
        ↓
Collect supported metadata / local documentation
        ↓
Resolve deterministic evidence
        ↓
Run Local AI documentation analysis where required
        ↓
Backend validation / capability canonicalization
        ↓
Persist capability evidence
        ↓
Ensure capability embeddings
        ↓
Device Knowledge ready
```

If Local AI or its configured local runtime such as Ollama is unavailable, the application may reach a **partial Device Knowledge** state rather than failing completely.

In that degraded state:

- seeded/reference Keyword Fast Path queries remain usable;
- valid deterministic and previously persisted evidence may remain usable;
- dynamic capability discovery and semantic coverage may be incomplete.

Long-running Local-AI indexing should not unnecessarily block the primary recommendation UI.

This lifecycle remains local-first. It must not imply a cloud-AI dependency,
online crawling, or continuous filesystem monitoring.

### 15.2 Subsequent-start reconciliation

Subsequent starts should reconcile current device state against persisted state instead of repeating all expensive analysis unconditionally.

Conceptually:

```text
Application startup
        ↓
Lightweight application inventory
        ↓
Compare with persisted device state
        ↓
new / changed / unchanged / removed
        ↓
Process only affected applications and sources
        ↓
Reuse valid unchanged knowledge
        ↓
Update Device Knowledge
```

Rules:

- unchanged applications should reuse valid persisted metadata/documentation/evidence where possible;
- unchanged successfully analyzed documentation should not be reprocessed unnecessarily;
- new applications should be collected, analyzed, and indexed;
- changed applications or changed documentation should invalidate and refresh only affected knowledge where practical;
- removed applications should be pruned from current device-specific state according to repository ownership rules;
- removing an application from device state must not remove unrelated curated/reference catalog knowledge;
- source content hashes and relevant model/version identifiers should be used to decide whether documentation analysis can be reused;
- a successfully analyzed unchanged source/model combination should be skipped;
- changed sources or relevant model changes should be eligible for re-analysis;
- manual rescan may force a fresh inventory, but should not imply unnecessary Local-AI re-analysis of unchanged inputs;
- failed refresh/reconciliation must not be recorded as a successful fresh state;
- where possible, preserve the previous valid Device Knowledge after recoverable refresh failures;
- do not build scan history unless explicitly required;
- do not implement continuous filesystem monitoring as part of this lifecycle.

`AGENTS.md` defines the target invariant. The exact current implementation status and any gap between current full-snapshot scanning and target incremental reconciliation belong in `docs/architecture.md`.

---

## 16. Error Handling

Use structured errors across Rust/Tauri IPC.

Do not reduce domain/platform failures to opaque strings if the current architecture supports structured fields.

Useful structured error information may include:

- kind;
- message;
- operation;
- platform;
- relevant safe context.

Do not expose sensitive/unnecessary filesystem details to the frontend.

Expected device-data problems should not crash the application.

Avoid runtime `unwrap()`, `expect()`, or `panic!()` when processing untrusted external filesystem, registry, metadata, documentation, or model data.

Test-only assertions are acceptable.

---

## 17. SQLite and Persistence

SQLite with `rusqlite` is the project persistence layer.

The repository/database implementation is the source of truth for the current schema.

Do not duplicate the database schema in `AGENTS.md`.

SQLite remains the MVP persistence layer for local embedding vectors, including
capability embeddings and document chunk embeddings. Do not add an external
vector database or a second local database/process for the MVP Document
Knowledge Index.

Stable persistence principles:

- curated catalog data and detected device state remain separate;
- evidence remains explicit and provenance-aware;
- frontend never accesses SQLite directly;
- platform collectors should not bypass repository/service boundaries without a clear architectural reason;
- repeated scans/resolution runs should not produce uncontrolled duplicates;
- successful full scans should represent the current device snapshot;
- stale detected applications should not remain indefinitely as currently installed;
- schema changes use the project migration mechanism;
- do not create redundant platform-specific tables when the shared model is sufficient.

---

## 18. Frontend / Backend Boundary

Frontend must not access SQLite directly.

Correct architecture:

```text
React
  ↓
Frontend service
  ↓
Typed Tauri IPC
  ↓
Rust command
  ↓
Application/service layer
  ↓
Repository / platform API
  ↓
SQLite / operating system
```

System access and persistence belong to Rust.

React is responsible for:

- UI;
- user interaction;
- presentation state;
- lightweight view-only filtering/sorting where appropriate.

Do not put domain inference, capability mapping, ranking, platform scanning, or persistence logic inside React components.

Do not create a duplicate hardcoded application or capability catalog in the frontend.

---

## 19. UI Direction

The application should behave more like a Spotlight/Raycast command palette than a traditional desktop dashboard.

Prefer one compact primary window with state transitions.

Typical states may include:

```text
idle
loading
recommendations
instructions
permissionRequired
lowConfidence
noResults
error
```

The exact frontend structure may evolve.

Avoid unnecessary pages.

Do not introduce React Router unless multiple independent screens become a real requirement.

A diagnostic/device-analysis surface is acceptable as a secondary feature.

The diagnostic surface must not replace the primary natural-language recommendation flow.

---

## 20. Diagnostic View

A diagnostic view may expose real local device-analysis data such as:

- detected applications;
- catalog match status;
- capability evidence;
- system tools;
- last successful scan;
- cache status;
- scan warning summary;
- manual Rescan.

The diagnostic application filter is a simple list filter.

It is not intent detection.

Do not reuse the main natural-language input as an application-name search field.

Diagnostic data must come from real backend/SQLite state.

Do not introduce fake frontend scan results.

---

## 21. Launching and Instructions

The user may eventually:

- launch a detected local application;
- open a supported system function;
- view a short instruction.

Launching must:

- happen only after explicit user action;
- use validated known paths, identifiers, or platform APIs;
- never execute arbitrary natural-language query text;
- never execute arbitrary model output as a shell command;
- preserve platform safety boundaries.

Instructions may come from:

- curated application instructions;
- locally discovered documentation;
- explicitly implemented official-documentation fallback.

---

## 22. Official Documentation Fallback

Online documentation lookup is optional and must be implemented only through an explicit task.

If implemented:

- prefer official vendor/product documentation;
- preserve source/provenance;
- keep local evidence distinct from online evidence;
- do not silently override stronger local/curated evidence;
- handle offline/network failure explicitly;
- do not turn web lookup into general web crawling;
- do not send local private device data unnecessarily.

The core MVP must not depend on network access to function.

---

## 23. Screen Analysis

Screen analysis is secondary to the primary recommendation flow.

**Deferred.** Screen analysis and the visual walkthrough are out of scope
for the current body of work. They are reconsidered only after the
retrieval and answer-generation flow is complete, and only if time allows.
Do not begin work here without an explicit scope change.

If implemented in the MVP:

- it is initiated explicitly by the user;
- it captures one screenshot;
- required permission is requested explicitly;
- OCR runs locally;
- OCR text is additional intent context only;
- temporary screenshot data is removed where practical;
- there is no continuous screen monitoring;
- there is no autonomous UI interaction.

Conceptually:

```text
Explicit screen capture
        ↓
Local OCR
        ↓
Additional query context
        ↓
Intent Detection
```

Do not build:

- screenshot editor;
- marker tools;
- shapes;
- screenshot annotations;
- edited screenshot export workflow;
- continuous overlays;
- click-through overlays.

---

## 24. Privacy

Prefer local processing.

The default MVP must not:

- continuously capture the screen;
- permanently store screenshots without an explicit feature requirement;
- collect hidden keyboard input;
- automatically upload user files;
- require cloud AI;
- store query history by default;
- store user feedback history by default;
- send detected application lists or local paths to remote services without an explicit feature requirement.

Screen analysis requires explicit user action.

Local-model inference should remain local/offline.

---

## 25. Out of Scope Unless Explicitly Added

Do not implement without an explicit scope change:

- permanent background screen monitoring;
- continuous live screen analysis;
- automatic UI clicking;
- autonomous execution without confirmation;
- automatic application installation;
- full AI chat;
- large local LLM;
- mandatory cloud LLM/API;
- browser extension;
- cloud synchronization;
- plugin ecosystem;
- complex screenshot editor;
- markers/shapes/annotation tools;
- edited screenshot export workflow;
- live interactive overlay;
- click-through overlay;
- persistent query-history system;
- persistent user-feedback history;
- large dashboard-style UI;
- full feature parity between macOS, Windows, and Ubuntu;
- broad filesystem crawling;
- arbitrary shell execution;
- automatic general-purpose web crawling.

---

## 26. Engineering Principles

Prefer:

- simple implementations;
- clear module boundaries;
- strong typing;
- explicit interfaces;
- small functions and components;
- testable business logic;
- platform-independent domain logic;
- evidence-based discovery;
- deterministic behavior;
- local/private processing;
- incremental implementation;
- bounded scope;
- honest unsupported states.

Avoid:

- premature abstractions;
- unnecessary dependencies;
- business logic inside React components;
- OS-specific logic inside generic modules;
- speculative features;
- duplicate sources of truth;
- trusting model output without validation;
- hidden prompt-driven workflows;
- over-engineering;
- fake runtime data used as if real;
- broad refactors unrelated to the active task.

This is a student MVP, but the implementation should demonstrate good Software Engineering practices.

### 26.1. No Hardcoded Knowledge About the OS

**The app must derive everything it knows about the operating system and the
installed applications dynamically, at scan time. Hardcoded domain lists are
treated as defects.**

This follows directly from the problem statement: the system is meant to
discover the capabilities of an arbitrary operating system, so it cannot rely
on a priori knowledge of what that system contains.

Concretely, do not introduce:

- keyword lists that gate or classify user queries;
- fixed catalogs of capabilities, applications, or file types;
- enumerated metadata keys (`Info.plist`, registry, `.desktop`, ...);
- hardcoded application names, bundle identifiers, or menu paths;
- language-specific word lists of any kind.

Instead: read the value from the OS, or match by pattern.
Prefer `NS<...>UsageDescription` over a list of six known keys. Prefer a
similarity score over membership in a word list.

Hardcoded values are acceptable only for:

- algorithm parameters (thresholds, window sizes, batch limits);
- names of system APIs and filesystem paths;
- a minimal cold-start dataset, explicitly marked as provisional.

Three separate defects in week 5 shared this single root cause — a hardcoded
25-word action list that made all noun queries unreachable, a 12-entry
capability catalog used as a mandatory routing key, and a metadata key list
that named a key which does not exist while omitting one that does. See
`docs/research/decision-log-database.md` §6–7.

When a list feels necessary, first measure the real corpus on the machine and
justify the choice from data — not from documentation or recall.

### 26.2. Capabilities Are Read From the OS, Never Authored

**The capability catalog is derived from what the operating system declares
about itself. It is not hand-written, and it is not invented by a model
summarizing prose.**

On macOS the primary source is `/System/Library/Automator/*.action`: each
bundle declares a user-performable operation with a name, a summary,
keywords, an owning application, and typed input/output (`AMAccepts` /
`AMProvides`). Secondary structured sources are `Info.plist` declarations
(`NS*UsageDescription`, `LSApplicationCategoryType`, `NSServices`, UTI
declarations). Equivalent structured sources must be identified per platform
behind the existing platform adapter.

Consequences that are binding:

- A capability row whose `origin` is `seeded` is legacy. Do not add to it.
- Localized names come from the OS's own localization data
  (`InfoPlist.loctable`, `<locale>.lproj/InfoPlist.strings`), never from a
  translation step. The OS ships better translations than a local model
  produces, at no latency cost.
- Translation belongs at answer generation, where the model is already being
  called — not at indexing time and not on the query path.
- The locale to collect is read from the OS at runtime. Do not enumerate
  languages in code.

Background: the project began from the assumption that applications ship
local documentation to index. Measured on a real machine, 46 of 46 macOS
system applications declare `CFBundleHelpBookFolder` and none ship the
content — Help Viewer fetches it from the network. The OS does, however,
declare 227 Automator actions locally. See
`docs/os-derived-capability-catalog.md` and
`docs/research/decision-log-database.md` §8.

### 26.3. A Local Model Is Required

The application requires a running local model provider (Ollama) for
embeddings and for answer generation. This is a hard dependency, not a
degraded-mode option.

When the provider is unavailable the app states this plainly and points the
user at installation. It does not silently fall back to a partial result.
This does not weaken §25's exclusion of a *mandatory cloud* LLM: the
requirement is local and offline.

---

## 27. TypeScript Rules

- Use TypeScript for frontend code.
- React components use `.tsx`.
- Non-React TypeScript modules use `.ts`.
- Avoid `any` unless documented and justified.
- Reuse shared domain/IPC types.
- Prefer explicit props and result types.
- Do not duplicate backend domain concepts in ad-hoc frontend structures.
- Keep backend invocation in dedicated frontend service modules.
- Keep view-only helpers small and deterministic.

---

## 28. Rust / Tauri Rules

Keep Tauri commands small.

Put non-trivial logic into dedicated services/modules.

Use Rust for:

- system integration;
- filesystem access;
- application scanning;
- metadata collection;
- documentation collection;
- application launching;
- permissions;
- SQLite persistence;
- cache policy;
- deterministic recommendation business logic where appropriate;
- local-model runtime integration where appropriate.

Return structured errors.

Do not expose unnecessary filesystem or shell capabilities to the frontend.

Never execute arbitrary natural-language query text or local-model output as shell commands.

Prefer platform-neutral service interfaces with platform-specific adapters behind them.

---

## 29. Dependencies

Do not add dependencies without clear value.

Before adding a dependency:

1. check whether the project already has an appropriate dependency or standard-library solution;
2. prefer small, focused dependencies;
3. use target-specific dependencies for platform-specific code where practical;
4. avoid large frameworks for narrow tasks;
5. document why the dependency is needed when non-obvious.

Do not introduce network/cloud dependencies for functionality that is expected to remain local.

---

## 30. Testing Priorities

Priority test areas include:

- platform scanner behavior;
- scan error handling;
- application normalization/matching;
- scan cache and reconciliation policy;
- first-run Device Knowledge initialization;
- incremental new/changed/unchanged/removed application handling;
- metadata/documentation collection;
- documentation-analysis reuse/invalidation;
- capability evidence and provenance;
- dynamic capability discovery;
- Local-AI output validation;
- query normalization;
- Keyword Fast Path behavior;
- semantic retrieval;
- degraded behavior when Local AI is unavailable;
- candidate resolution;
- deterministic ranking;
- recommendation explanation;
- unknown-intent handling;
- no-candidate handling;
- semantic-unavailable handling;
- platform-independent logic;
- SQLite repository behavior;
- IPC integration;
- launching safety.

Intent evaluation should include Ukrainian and English queries.

Where relevant, evaluate:

```text
intent accuracy
top-1 recommendation accuracy
top-3 recommendation accuracy
semantic/OOD rejection behavior
model latency
model cold-start latency
memory usage
scanner detection rate
recommendation latency
Device Knowledge indexing/reconciliation behavior
```

Evaluation datasets and fixtures are **test/evaluation artifacts only**.

They must not be used as:

- runtime knowledge;
- production prompt examples;
- keyword rules;
- capability-discovery sources;
- detected-application data;
- recommendation evidence;
- runtime embeddings.

Removing evaluation fixtures from a production build must not change normal runtime recommendation knowledge.

Do not fabricate benchmark results.

Use fixture/fake-based tests for deterministic failure cases instead of modifying real system permissions or installations where practical.

---

## 31. Quality Gate

Before completing a coding task, run the repository quality gate:

```bash
npm run check
```

Run focused Rust tests as useful, for example:

```bash
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

If the task affects:

- runtime integration;
- build configuration;
- Tauri configuration;
- dependencies;
- packaging;
- native integration;

also run:

```bash
npm run build
```

or the appropriate Tauri build/check command.

Use:

```bash
git diff --check
```

for changed code/documentation.

If runtime behavior changed, verify that the application starts or perform the closest practical runtime/smoke verification.

Do not claim runtime verification on Windows/Linux unless it was actually performed in an appropriate environment.

Do not consider a task complete while relevant checks fail.

---

## 32. Git Conventions

One logical Trello coding card should normally use one branch from `main`.

Branch format:

```text
type/short-task-name
```

Examples:

```text
feature/candidate-resolver
feature/recommendation-ranking
feature/local-intent-model
fix/scan-error-handling
test/intent-engine
docs/update-architecture
```

Commit titles use simplified Conventional Commits:

```text
type: short summary
```

Common types:

```text
feat
fix
docs
refactor
test
chore
style
```

Commits should contain:

- a short title;
- a short English description;
- focused changes.

Do not make commits unless explicitly requested.

---

## 33. Documentation Ownership

Documentation responsibilities are intentionally separated.

### `AGENTS.md`

Contains stable project-wide rules:

- development constraints;
- architectural invariants;
- MVP boundaries;
- safety/privacy rules;
- testing/quality expectations;
- coding conventions.

Do not update `AGENTS.md` for ordinary feature work.

Do not update `AGENTS.md` merely because a planned component became implemented.

Do not let Codex rewrite its own project rules unless the user explicitly asks for that change.

### `docs/architecture.md`

This is the source of truth for the current architecture and implementation status.

It should document, where relevant:

- current architecture diagrams;
- current module/service boundaries;
- frontend/backend boundaries;
- platform adapter architecture;
- device-analysis pipeline;
- Device Knowledge lifecycle;
- current vs target first-run indexing;
- current vs target incremental reconciliation;
- cache behavior;
- intent pipeline;
- Candidate Resolver;
- Local AI boundary;
- semantic retrieval;
- deterministic ranking pipeline;
- SQLite data model;
- evidence model;
- privacy boundaries;
- current vs planned components;
- known platform limitations.

When architecture changes materially, update `docs/architecture.md` in the same task or in a dedicated documentation task.

Documentation must distinguish **current behavior** from **target behavior**.

Do not describe planned first-run indexing, incremental reconciliation, launch, walkthrough, screen OCR, or other future functionality as already implemented.

Do not rewrite project history as if the final hybrid architecture existed from the start. Historical design changes and experiments must remain represented truthfully where architecture/research history is documented.

### Trello cards / task prompts

Contain task-specific requirements, acceptance criteria, and temporary implementation scope.

Do not copy weekly status into `AGENTS.md`.

---

## 34. How to Handle Coding Tasks

When receiving a coding task:

1. Read `AGENTS.md`.
2. Read `docs/architecture.md`.
3. Inspect the current implementation relevant to the task.
4. Treat existing repository code/schema/tests as the implementation source of truth.
5. Preserve architecture unless the task explicitly changes it.
6. Implement only the requested Trello-card scope.
7. Avoid unrelated refactoring.
8. Reuse existing types/components/modules.
9. Do not create duplicate application/capability catalogs.
10. Preserve evidence/source information.
11. Validate local-model output before using it.
12. Keep platform-specific behavior behind platform boundaries.
13. Keep React free of persistence and recommendation-domain logic.
14. Add focused tests for the task.
15. Run relevant quality checks.
16. Explain what changed and what was tested.
17. Mention important remaining limitations.
18. Do not commit unless explicitly requested.

If requirements are ambiguous, prefer the interpretation that:

- keeps the MVP smaller;
- preserves current architectural boundaries;
- minimizes false positives;
- avoids speculative behavior;
- keeps processing local/private;
- does not invent unsupported functionality.

---

## 35. Reporting Task Completion

At the end of a coding task, report concisely:

- files changed;
- architectural/module changes;
- behavior implemented;
- important scope decisions;
- tests/checks run;
- runtime/smoke verification performed;
- important limitations;
- intentionally deferred work;
- schema/architecture discrepancies found.

Do not claim:

- runtime testing that was not performed;
- cross-platform compatibility that was not verified;
- AI/model accuracy without measurement;
- successful recommendation behavior without a real end-to-end path;
- installed application support without actual detection/evidence.

---

## 36. Stable Architecture Summary

The long-term MVP architecture should remain conceptually aligned with:

```text
                            LOCAL DEVICE
                                 │
                      ┌──────────┴──────────┐
                      │                     │
               Platform Adapter      Application Scanner
                      │                     │
                      └──────────┬──────────┘
                                 ↓
                       Detected Applications
                                 ↓
                     Metadata / Documentation
                                 ↓
                  ┌──────────────┴──────────────┐
                  │                             │
      Deterministic Evidence              Local AI
          Interpretation          Documentation Interpretation
                  │                             │
                  └──────────────┬──────────────┘
                                 ↓
                  Backend Validation / Canonicalization
                                 ↓
                 Capability Evidence + Embeddings
                                 ↓
                         Device Knowledge
                              SQLite
                                 │
                                 │
User Query → Normalization      │
                 ↓              │
         Keyword Fast Path      │
          │ accepted            │
          └──────────────→ Capability
          │ miss                ↑
          ↓                     │
     Semantic Retrieval ────────┘
          ↓ ambiguous
 Optional Local AI Shortlist Resolver
          ↓
       Capability
          ↓
   Candidate Resolver
          ↓
 Deterministic Ranking
          ↓
Explainable Recommendations
          ↓
   Launch / Instruction
```

The seeded/reference Keyword Fast Path remains operational without Local AI.

Local AI is required for full dynamic capability discovery and semantic coverage, but it must not determine application ranking or become the source of truth for application functionality.

The target Device Knowledge lifecycle is:

```text
first run
→ build device-specific knowledge from detected applications and local sources

subsequent run
→ reconcile current inventory with persisted state
→ reuse unchanged valid knowledge
→ process new/changed applications or sources
→ prune removed device state
```

The exact current implementation status of this lifecycle belongs in `docs/architecture.md`.

Optional explicit screen context may feed additional local OCR text into intent detection:

```text
Explicit Screen Capture
        ↓
Local OCR
        ↓
Additional Query Context
        ↓
Intent Detection
```

The main engineering value of the project is the combination of:

- natural-language intent recognition;
- platform-independent capability modelling;
- discovery of tools actually available on the device;
- source-aware metadata/documentation-based capability evidence;
- backend-validated dynamic capability discovery;
- local semantic retrieval;
- deterministic candidate resolution and ranking;
- explainable recommendations;
- incremental Device Knowledge lifecycle;
- cross-platform adapter architecture;
- privacy-focused local processing.

Keep new implementation decisions aligned with these principles.
