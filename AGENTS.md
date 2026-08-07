# Project Context and Development Instructions

## Project

**Working name:** Local Tool Recommender

This is a master's Software Engineering project.

The application is a cross-platform desktop tool that helps a user find an appropriate local or system tool for a task described in natural language.

Example:

> "How can I compress a video?"

The application should:

1. understand the user's task;
2. map it to a platform-independent capability;
3. inspect tools actually available on the device;
4. collect available application metadata and documentation evidence;
5. determine which detected tools support the required capability;
6. rank suitable options;
7. explain the recommendation;
8. allow the user to open the selected tool or view a short instruction.

The project is primarily an engineering project.

Prefer:

- simple UI;
- explicit architecture;
- domain modelling;
- platform abstraction;
- local/private processing;
- testable business logic;
- evidence-based capability discovery;
- explainable recommendation logic.

Do not prioritize visual complexity over engineering value.

---

## Main MVP Flow

The main user flow is:

1. User opens the application using a global keyboard shortcut.
2. A compact command-palette window appears.
3. User enters a task in Ukrainian or English.
4. The query is normalized.
5. The system determines the user's intent.
6. The intent is mapped to one of the supported platform-independent capabilities.
7. The system checks applications and system tools actually detected on the device.
8. Available capability evidence is resolved from:

   - curated mappings;
   - application metadata;
   - local documentation;
   - discovered evidence.

9. Suitable tools are ranked using deterministic criteria.
10. Up to three recommendations are displayed.
11. The application explains why each tool was recommended.
12. The user can open the tool or view a short instruction.

Conceptually:

```text
Natural-language query
        ↓
Query normalization
        ↓
Intent detection
        ↓
Capability
        ↓
Detected applications
        ↓
Capability evidence
        ↓
Candidate resolver
        ↓
Deterministic ranking
        ↓
Explainable recommendations
        ↓
Open tool / show instruction
```

---

## Intent Detection Strategy

Intent detection is hybrid.

The application must remain functional without cloud processing.

MVP strategy:

```text
Normalized query
      ↓
Keyword / rule baseline
      ↓
Lightweight local LLM or semantic model
      ↓
Structured capability result
```

The keyword/rule engine must remain available as:

- a deterministic baseline;
- a fallback;
- a comparison point for evaluation;
- a recovery path if the local model fails or times out.

The local model may be used for:

- intent classification;
- query normalization assistance;
- semantic comparison between a query and supported capabilities;
- handling alternative phrasing in Ukrainian and English.

The local model must NOT:

- invent new capability IDs;
- directly launch tools;
- generate arbitrary shell commands;
- be treated as the source of truth about installed applications;
- assume that an application supports a capability without evidence;
- perform autonomous actions.

The model must classify only against the currently supported capability set.

Preferred structured output:

```json
{
  "capabilityId": "video.compress",
  "confidence": 0.92,
  "alternatives": ["video.convert"]
}
```

The exact local model/runtime should be selected through a separate benchmark task.

Selection criteria include:

- Ukrainian query quality;
- English query quality;
- classification accuracy;
- latency;
- memory usage;
- model size;
- local/offline execution;
- integration complexity.

Do not introduce a large local LLM.

Do not introduce a mandatory cloud AI dependency.

---

## Capability Model

Capabilities describe WHAT the user wants to achieve, independently of operating system or application.

Initial MVP capabilities:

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

Do not let the local model dynamically create additional capability IDs.

Adding new capability groups requires an explicit task.

---

## Application Knowledge Model

There are three different kinds of application knowledge and they must not be mixed.

### 1. Curated application catalog

Known applications stored in `applications`.

Examples:

- Preview
- HandBrake
- FFmpeg
- Snipping Tool
- Tesseract

The catalog is reference knowledge.

A catalog entry does NOT mean the application is installed on the current device.

### 2. Detected applications

Applications actually found on the current device are stored in `detected_applications`.

Examples of detected properties:

- name;
- path;
- version;
- platform;
- bundle/package identifier;
- catalog application reference when known;
- scan timestamp.

`applications` and `detected_applications` are different concepts.

### 3. Capability evidence

Capabilities of detected applications may be supported by evidence from:

- curated `application_capabilities`;
- operating-system/application metadata;
- local Help Books;
- local HTML/PDF documentation;
- man pages;
- official documentation fallback;
- deterministic inference rules;
- lightweight local model inference where appropriate.

The system should prefer stronger evidence over weaker inference.

---

## Evidence-Driven Capability Discovery

The MVP should not rely only on manually prepared application mappings.

The target discovery pipeline is:

```text
Platform Adapter
      ↓
Application Scanner
      ↓
Detected Applications
      ↓
Metadata Collectors
      ↓
Documentation Collectors
      ↓
Capability Evidence
      ↓
Capability Resolver
```

The goal is to allow the system to discover useful capabilities for applications that are not fully represented in the curated catalog.

However, discovery must remain evidence-based.

The local model must analyze collected evidence, not hallucinate application functionality from the application name alone.

Example:

```text
Detected application
      ↓
Local Help text:
"Combine multiple documents into a single PDF"
      ↓
Capability inference
      ↓
pdf.merge
      ↓
confidence + evidence source
```

---

## SQLite Data Model

Current tables:

```text
applications
capabilities
application_capabilities
capability_examples
application_instructions
detected_applications
schema_migrations
```

Their roles:

### `applications`

Curated catalog of known system and third-party tools.

### `capabilities`

Supported platform-independent tasks.

### `application_capabilities`

Known curated application → capability mappings.

These mappings are reference knowledge and should remain explainable.

### `capability_examples`

Example Ukrainian and English queries for capabilities.

These are not user query history.

### `application_instructions`

Short known instructions for supported applications.

### `detected_applications`

Applications actually detected on the current device.

Do not seed this table with fake installed applications.

### `schema_migrations`

Database schema migration tracking.

---

## Planned Discovery Tables

When metadata/documentation discovery is implemented, prefer adding explicit evidence tables instead of adding many unrelated columns to `applications`.

### `application_metadata`

Stores metadata collected for detected applications.

Possible fields:

```text
id
detected_application_id
source_type
key
value
collected_at
```

Example sources:

```text
info_plist
desktop_entry
registry
package_manifest
```

Example metadata:

```text
bundle_identifier
version
document_type
export_type
url_scheme
mime_type
category
keyword
```

### `documentation_sources`

Stores discovered documentation locations.

Possible fields:

```text
id
detected_application_id
source_type
location
title
last_checked_at
```

Possible source types:

```text
macos_help_book
local_html
local_pdf
man_page
official_url
```

Do not store large documentation bodies directly in `applications`.

### `capability_evidence`

Stores evidence supporting a detected application → capability relationship.

Possible fields:

```text
id
detected_application_id
capability_id
source_type
source_ref
evidence_text
confidence
inference_method
created_at
```

Example `inference_method` values:

```text
curated
metadata_rule
documentation_rule
local_model
```

This table is intended to support explainability and later evaluation.

Do not add a large static `operating_system_capabilities` table unless a real requirement appears.

System tools may continue to be represented as applications/tools with platform and system-tool metadata.

---

## Technology Stack

Frontend:

- React
- TypeScript
- Vite

Desktop/runtime:

- Tauri 2

Backend/system integration:

- Rust
- Tauri commands

Data:

- SQLite with `rusqlite`

AI / semantic analysis:

- lightweight local model selected through benchmarking;
- keyword/rule baseline remains available;
- no mandatory cloud inference.

Primary development platform:

- macOS

Secondary platforms:

- Windows
- Ubuntu

macOS receives the full MVP implementation.

Windows and Ubuntu use the same domain logic but require only basic platform adapters during the MVP.

---

## Platform Architecture

Operating-system-specific behavior must be isolated behind platform interfaces.

Conceptually:

```text
Domain / Application Logic
        ↓
Platform Interfaces
        ↓
┌──────────────┬──────────────┬──────────────┐
│ macOS Adapter│Windows Adapter│ Linux Adapter│
└──────────────┴──────────────┴──────────────┘
```

Platform-dependent behavior includes:

- operating-system information;
- installed application scanning;
- application metadata collection;
- documentation discovery;
- system-tool discovery;
- application launching;
- screen capture;
- permissions.

Do not put platform detection or shell commands directly inside React components.

Do not put macOS-specific behavior inside generic domain modules.

macOS is the primary implementation target.

Windows and Ubuntu may initially return limited or explicitly unsupported results.

---

## macOS Discovery Scope

For detected macOS applications, the MVP may collect:

- application name;
- path;
- bundle identifier;
- version;
- relevant `Info.plist` values;
- supported document/content types;
- export types where available;
- URL schemes;
- local Help Book availability;
- other useful local documentation references.

Metadata does not automatically prove a capability.

For example:

```text
supports PDF
```

does not automatically mean:

```text
pdf.merge
```

Capability inference must preserve the evidence source and confidence.

---

## Windows / Ubuntu Discovery Scope

Windows and Ubuntu receive basic discovery adapters during the MVP.

The architecture should allow collectors such as:

Windows:

- installed application information;
- package/application identifiers;
- known local metadata;
- official help/documentation references where available.

Ubuntu/Linux:

- `.desktop` entries;
- executable information;
- MIME types;
- categories;
- keywords;
- actions;
- man pages where available.

Full discovery parity with macOS is not required.

---

## Recommendation Principles

Recommendations should prefer tools that are:

1. relevant to the requested capability;
2. actually detected/available;
3. supported by stronger capability evidence;
4. local;
5. free;
6. system/official tools where appropriate;
7. privacy-friendly;
8. simple for the requested task.

Ranking should remain deterministic in the MVP.

The local LLM should not directly calculate the final ranking.

Possible ranking inputs include:

```text
capability match
evidence confidence
installed/detected
local
system tool
free
requires internet
ease of use
supported format
```

The exact ranking formula may evolve.

The recommendation system must be explainable.

Do not return only a score.

Example:

> HandBrake is recommended because it is installed, works locally, is free, and has strong evidence for video compression.

---

## Frontend / Backend Data Boundaries

Frontend must not access SQLite directly.

Correct architecture:

```text
React
  ↓
Frontend service
  ↓
Tauri IPC
  ↓
Rust command
  ↓
Service / repository
  ↓
SQLite / platform API
```

System access and persistence belong to Rust.

React is responsible for UI and user interaction.

The current CommandPalette may continue using UI-only mock data until the real query → intent → capability → recommendations pipeline is integrated.

Do not create a second hardcoded catalog in React.

Backend catalog/application data must come from SQLite.

---

## UI Direction

The application should behave more like a Spotlight/Raycast command palette than a traditional desktop dashboard.

Avoid unnecessary pages.

The primary UI is one compact window with state transitions.

Expected states:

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

Do not introduce React Router unless multiple independent pages become a real requirement.

A full user-facing installed-applications dashboard is not required for the MVP.

A lightweight development/debug view for detected applications is acceptable.

---

## Frontend Structure

Use the general structure:

```text
src/
├── components/
│   ├── ui/
│   └── states/
├── features/
│   ├── command-palette/
│   ├── recommendations/
│   ├── instructions/
│   └── screen-analysis/
├── services/
├── stores/
├── types/
├── App.tsx
├── main.tsx
└── vite-env.d.ts
```

Guidelines:

- `components/ui` contains small reusable UI primitives.
- `components/states` contains reusable state UI.
- `features` contains feature-specific logic and UI.
- `services` contains frontend integration with Tauri.
- `stores` is reserved for genuinely shared state.
- `types` contains shared TypeScript types.

Do not introduce a global state library without a demonstrated need.

---

## Screen Analysis

Screen analysis is secondary to the main recommendation flow.

MVP requirements:

- initiated explicitly by the user;
- captures one screenshot;
- asks for required permission;
- performs OCR locally;
- uses OCR text only as additional intent context;
- does not continuously monitor the screen;
- does not automatically interact with visible UI;
- deletes temporary screenshot data after processing where practical.

Conceptually:

```text
Explicit screen capture
        ↓
Local OCR
        ↓
Additional query context
        ↓
Intent detection
```

Do not build a screenshot editor.

Do not add:

- marker tools;
- shapes;
- screenshot annotations;
- edited screenshot export;
- interactive overlays;
- click-through overlays.

---

## Instructions and Launching

The user may:

- launch a detected local application;
- open a supported system function;
- view a short instruction.

Launching must:

- happen only after explicit user action;
- use validated known paths or platform APIs;
- never execute arbitrary user text as a shell command.

Instructions may come from:

1. curated `application_instructions`;
2. locally discovered documentation;
3. official documentation fallback where implemented.

---

## Privacy

Prefer local processing.

MVP must not:

- continuously capture the screen;
- store screenshots permanently without an explicit feature requiring it;
- collect hidden keyboard input;
- automatically upload user files;
- require cloud AI;
- keep query history or feedback logs as part of the default MVP.

Screen analysis must require explicit user action.

---

## Out of Scope for MVP

Do not implement unless project scope is explicitly changed:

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
- query-history storage;
- user-feedback history storage;
- full feature parity between macOS, Windows and Ubuntu;
- large dashboard-style UI.

---

## Engineering Principles

Prefer:

- simple implementations;
- clear module boundaries;
- strong typing;
- explicit interfaces;
- small functions/components;
- testable business logic;
- platform-independent domain logic;
- evidence-based discovery;
- local/private processing;
- incremental implementation.

Avoid:

- premature abstractions;
- unnecessary dependencies;
- business logic inside React components;
- OS-specific logic inside generic modules;
- speculative features;
- trusting LLM output without validation;
- large hidden prompt-driven workflows;
- over-engineering.

This is a student MVP, but the implementation should demonstrate good Software Engineering practices.

---

## TypeScript Rules

- Use TypeScript for frontend code.
- React components use `.tsx`.
- Non-React TypeScript modules use `.ts`.
- Avoid `any` unless documented.
- Reuse shared domain types.
- Prefer explicit props types.
- Do not duplicate domain concepts.

---

## Rust / Tauri Rules

- Keep Tauri commands small.
- Put non-trivial logic in dedicated modules/services.
- Use Rust for:

  - system integration;
  - filesystem access;
  - application scanning;
  - metadata collection;
  - documentation collection;
  - application launching;
  - permissions;
  - SQLite persistence;
  - local-model runtime integration where appropriate.

- Return structured errors.
- Do not expose unnecessary filesystem or shell capabilities to frontend.
- Never execute arbitrary query/model text as shell commands.

---

## Testing

Priority test areas:

- scanner behavior;
- application normalization;
- metadata collection;
- capability evidence;
- query normalization;
- keyword intent baseline;
- local model intent classification;
- keyword vs local-model comparison;
- intent → capability mapping;
- ranking;
- explanation generation;
- platform-independent logic;
- SQLite repository behavior;
- IPC integration;
- error handling.

Intent evaluation should include Ukrainian and English queries.

Useful metrics:

```text
intent accuracy
top-1 recommendation accuracy
top-3 recommendation accuracy
model latency
memory usage
scanner detection rate
recommendation latency
```

---

## Quality Gate

Before completing any coding task:

```bash
npm run check
```

The quality gate should cover the configured frontend and Rust checks.

If the task affects:

- runtime integration;
- build configuration;
- Tauri configuration;
- dependencies;
- packaging;

also run:

```bash
npm run build
```

or the appropriate Tauri build command when required.

If runtime behavior changed, verify the application starts successfully.

Do not consider a task complete while the relevant quality checks fail.

---

## Git Conventions

One logical Trello coding card should normally use one branch from `main`.

Branch format:

```text
type/short-task-name
```

Examples:

```text
feature/platform-adapter
feature/macos-app-scanner
feature/application-metadata
feature/capability-evidence
feature/local-intent-model
feature/recommendation-ranking
fix/scanner-permission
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

Commits should contain a short title and short English description.

Keep commits focused.

Do not make commits unless explicitly requested.

---

## How to Handle Tasks

When receiving a coding task:

1. Read this file first.
2. Inspect the current implementation before modifying files.
3. Preserve the architecture unless the task explicitly changes it.
4. Implement only the requested Trello-card scope.
5. Avoid unrelated refactoring.
6. Reuse existing types/components/modules.
7. Do not add dependencies without clear value.
8. Do not create duplicate application/capability catalogs.
9. Preserve evidence/source information when inferring capabilities.
10. Validate local-model output before using it.
11. Run the relevant quality checks.
12. Explain what changed and what was tested.
13. Mention remaining limitations relevant to the task.
14. Do not commit unless explicitly requested.

When requirements are ambiguous, prefer the interpretation that keeps the MVP smaller and consistent with this document.

---

## Architecture Documentation

Detailed architecture belongs in:

```text
docs/architecture.md
```

`AGENTS.md` contains development constraints and the high-level pipeline.

`docs/architecture.md` should contain:

- current architecture diagram;
- frontend/backend boundaries;
- platform adapter architecture;
- discovery pipeline;
- intent pipeline;
- local-model boundary;
- ranking pipeline;
- SQLite data model;
- evidence model;
- privacy boundaries;
- current vs planned modules.

When architecture changes materially, update `docs/architecture.md` in the same task or in a dedicated documentation task.

The final thesis architecture section should be derived from the implemented architecture, not from an outdated initial plan.

---

## Current Project Direction

The target MVP architecture is:

```text
                         LOCAL DEVICE
                              │
                  ┌───────────┴───────────┐
                  │                       │
           Platform Adapter       Application Scanner
                  │                       │
                  └──────────┬────────────┘
                             ↓
                   Detected Applications
                             ↓
                    Metadata Collectors
                             ↓
                Documentation Collectors
                             ↓
                    Capability Evidence
                             ↓
                          SQLite
                             │
                             │
User Query → Normalization   │
                ↓            │
         Keyword Baseline    │
                ↓            │
    Lightweight Local Model  │
                ↓            │
            Capability ──────┘
                ↓
        Candidate Resolver
                ↓
     Deterministic Ranking
                ↓
 Explainable Recommendations
                ↓
       Launch / Instruction
```

Optional context:

```text
Explicit Screen Capture
        ↓
Local OCR
        ↓
Additional Query Context
        ↓
Intent Detection
```

The main engineering value is the combination of:

- natural-language intent recognition;
- lightweight local semantic processing;
- platform-independent capability modelling;
- discovery of tools actually available on the device;
- metadata/documentation-based capability evidence;
- explainable deterministic ranking;
- cross-platform adapter architecture;
- privacy-focused local processing.

Keep new implementation decisions aligned with this direction.
