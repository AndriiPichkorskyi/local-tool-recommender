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

The target product flow is:

```text
Natural-language query
        ↓
Query normalization
        ↓
Intent detection
        ↓
Platform-independent capability
        ↓
Candidate resolver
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

The device-analysis side is:

```text
Platform Adapter
        ↓
Application Scanner
        ↓
Detected Applications
        ↓
Metadata / Documentation Collectors
        ↓
Capability Evidence
        ↓
SQLite
```

These pipelines are related but must remain modular.

Intent detection must not become application discovery.

Application discovery must not become recommendation ranking.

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

## 6. Keyword Baseline and Local Model

The project may use a hybrid intent strategy.

### Keyword / rule engine

The keyword/rule engine should remain available as:

- a deterministic baseline;
- a fallback;
- an evaluation baseline;
- a recovery path when a local model fails, times out, or produces invalid output.

### Lightweight local model

A lightweight local model may be used for:

- intent classification;
- semantic comparison with supported capabilities;
- alternative phrasing in Ukrainian and English;
- structured classification against the known capability set.

The model must not:

- invent capability IDs;
- invent installed applications;
- assume an application supports a capability without evidence;
- directly rank applications;
- directly launch applications;
- generate or execute arbitrary shell commands;
- perform autonomous actions;
- become a mandatory cloud dependency.

All local-model output must be validated before it enters domain logic.

The exact model/runtime must be selected through explicit benchmarking or a dedicated task.

Do not introduce a large local LLM without an explicit project decision.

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

## 8. Unknown Intent and No-Candidate States

The product must distinguish these two states.

### Unknown intent

The system cannot reliably map the query to a supported capability.

Behavior:

- do not invent a capability;
- do not run ranking;
- return an explicit low-confidence/unknown state;
- the UI may ask the user to rephrase or show supported examples.

### Known intent, no local candidates

The system recognizes the capability but cannot find a suitable locally available tool with sufficient evidence.

Behavior:

- keep the recognized capability;
- return an explicit no-candidate state;
- do not substitute an uninstalled application;
- do not fabricate a recommendation.

These states are not interchangeable.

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
- structured launch target;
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
- explicitly supported local-model inference when later justified;
- other explicit evidence sources defined by the architecture.

The system should prefer stronger evidence over weaker inference.

Evidence must retain provenance.

---

## 10. Evidence-Driven Capability Discovery

Capability discovery must remain evidence-based.

Preferred pipeline:

```text
Detected Application
        ↓
Collected metadata / documentation
        ↓
Deterministic evidence interpretation
        ↓
Capability Evidence
```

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
local_model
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

## 15. Scan Cache

SQLite is the persistent source of device-analysis cache state.

Do not add an unnecessary second in-memory scan cache unless there is a demonstrated need.

The cache policy should remain owned by Rust/application logic, not React.

Conceptually:

```text
fresh valid cache
→ reuse SQLite device-analysis results

missing / stale / invalid cache
→ full device-analysis refresh

manual Rescan
→ force full refresh
```

Cache freshness policy, refresh interval, and cache/scanner version must be centralized and testable.

A failed refresh must not be recorded as a successful fresh scan.

Where possible, preserve the previous valid cache after a failed refresh.

Do not build scan history unless explicitly required.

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
- scan cache policy;
- metadata/documentation collection;
- capability evidence;
- query normalization;
- keyword intent baseline;
- local-model intent classification;
- candidate resolution;
- ranking;
- recommendation explanation;
- unknown-intent handling;
- no-candidate handling;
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
model latency
model cold-start latency
memory usage
scanner detection rate
recommendation latency
```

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
- cache behavior;
- intent pipeline;
- candidate resolver;
- local-model boundary;
- ranking pipeline;
- SQLite data model;
- evidence model;
- privacy boundaries;
- current vs planned components;
- known platform limitations.

When architecture changes materially, update `docs/architecture.md` in the same task or in a dedicated documentation task.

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
                     Capability Evidence
                              ↓
                            SQLite
                              │
                              │
User Query → Normalization    │
                ↓             │
        Intent Detection      │
                ↓             │
            Capability ───────┘
                ↓
        Candidate Resolver
                ↓
      Deterministic Ranking
                ↓
    Explainable Recommendations
                ↓
       Launch / Instruction
```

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
- metadata/documentation-based capability evidence;
- deterministic candidate resolution and ranking;
- explainable recommendations;
- cross-platform adapter architecture;
- privacy-focused local processing.

Keep new implementation decisions aligned with these principles.
