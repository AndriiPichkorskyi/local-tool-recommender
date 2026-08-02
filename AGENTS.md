# Project Context and Development Instructions

## Project

**Working name:** Local Tool Recommender

This is a master's Software Engineering project.

The application is a cross-platform desktop tool that helps a user find an appropriate local or system tool for a task described in natural language.

Example:

> "How can I compress a video?"

The application should understand the user's intent, determine the required capability, inspect available tools on the device, rank suitable options, explain the recommendation, and allow the user to open the selected tool or view a short instruction.

The project is primarily an engineering project. Prefer simple UI and strong architecture, domain modelling, platform abstraction, testing, and explainable recommendation logic over visual complexity.

---

## Main MVP Flow

The main user flow is:

1. User opens the application using a global keyboard shortcut.
2. A compact command-palette window appears.
3. User enters a task in natural language.
4. The system determines the user's intent.
5. The intent is mapped to a platform-independent capability.
6. The system checks available system functions and installed applications.
7. Suitable tools are ranked.
8. Up to three recommendations are displayed.
9. The application explains why each tool was recommended.
10. The user can open the tool or view a short instruction.

Optional screen context flow:

1. User explicitly selects "Analyze screen".
2. The application checks screen-capture permission.
3. One screenshot is captured.
4. OCR is performed locally.
5. Extracted text is used only as additional context for intent detection.
6. The temporary screenshot should not be permanently stored.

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

- SQLite

Primary development platform:

- macOS

Secondary platforms:

- Windows
- Ubuntu

macOS receives the full MVP implementation.

Windows and Ubuntu should use the same domain logic but only require basic platform adapters during the MVP.

---

## UI Direction

The application should behave more like **Spotlight / Raycast command palette** than a traditional multi-page desktop application.

Avoid creating dashboards or unnecessary pages.

The main interface is one compact window with different states.

Expected states:

- idle
- loading
- recommendations
- instructions
- permission required
- low confidence
- no results
- error

Do not introduce React Router unless there is a real requirement for multiple independent pages.

---

## Frontend Structure

Use the following general structure:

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
- `components/states` contains reusable loading, empty, and error states.
- `features` contains feature-specific UI and logic.
- `services` contains frontend integration with Tauri commands or other infrastructure.
- `stores` is reserved for shared application state. Do not introduce a global state library unless local React state becomes insufficient.
- `types` contains shared TypeScript types and interfaces.

Prefer feature-oriented organization over a large generic component folder.

---

## Planned Domain Model

Important domain concepts include:

### Capability

A platform-independent description of what the user wants to achieve.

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

### Application

A system or third-party tool available on a device.

Possible properties include:

- id
- name
- platform
- executable/path
- installed
- systemTool
- free
- local
- requiresInternet

### ToolCapability

Connects an application with one or more capabilities.

### Recommendation

Represents a ranked tool recommendation.

Possible properties include:

- application
- capability
- score
- explanation
- installed
- local
- free
- systemTool

These models may evolve. Keep domain logic independent from React components and operating-system-specific code.

---

## Initial Supported Capabilities

The MVP targets approximately 12 common tasks:

1. Take a screenshot — `screen.capture`
2. Record the screen — `screen.record`
3. Extract text from an image — `image.ocr`
4. Resize an image — `image.resize`
5. Convert an image — `image.convert`
6. Compress a video — `video.compress`
7. Convert a video — `video.convert`
8. Merge PDFs — `pdf.merge`
9. Split a PDF — `pdf.split`
10. Batch rename files — `files.batch_rename`
11. Create or extract archives — `files.archive`
12. View system information — `system.info`

Do not add large new capability groups without an explicit task.

---

## Recommendation Principles

Recommendations should prefer tools that are:

1. already installed;
2. available locally;
3. free;
4. official/system tools where appropriate;
5. privacy-friendly;
6. easy to use for the requested task.

The recommendation system must be explainable.

Do not return only a score. The UI should eventually be able to explain a result, for example:

> Preview is recommended because it is already installed, works locally, and supports this task without additional software.

The exact ranking formula will be implemented later and may evolve.

---

## Intent Detection

For the MVP, prefer the simplest reliable implementation first.

Initial approach:

- keywords;
- synonyms;
- rules;
- test queries.

Possible later extension:

- local embeddings;
- lightweight local semantic model.

Do not introduce a large local LLM or cloud AI dependency unless explicitly requested.

The application should remain functional without mandatory cloud processing.

---

## Platform Architecture

Operating-system-specific functionality must be isolated behind adapters.

Conceptually:

```text
Domain / Application logic
        ↓
Platform interfaces
        ↓
macOS adapter
Windows adapter
Linux adapter
```

Examples of platform-dependent behavior:

- installed application scanning;
- application launching;
- system information;
- screen capture;
- permissions;
- OS-specific system tools.

Do not put platform detection or shell commands directly inside React components.

macOS is the primary implementation target.

Windows and Ubuntu adapters may initially contain limited functionality or explicit unsupported results.

---

## Screen Analysis

Screen analysis is secondary to the main recommendation flow.

MVP requirements:

- initiated explicitly by the user;
- captures one screenshot;
- asks for required permission;
- performs OCR locally where practical;
- uses OCR text as additional context;
- does not continuously monitor the screen;
- does not automatically interact with visible UI elements.

Do not build a screenshot editor.

Do not add drawing tools, shapes, markers, or annotated image export unless the project scope is explicitly changed.

---

## Out of Scope for MVP

Do not implement these features unless explicitly requested:

- permanent background screen monitoring;
- continuous live screen analysis;
- automatic UI clicking;
- autonomous execution without confirmation;
- automatic application installation;
- full AI chat;
- large local LLM;
- browser extension;
- cloud synchronization;
- plugin ecosystem;
- complex screenshot editor;
- annotation tools;
- full feature parity between macOS, Windows, and Ubuntu;
- large dashboard-style UI.

When a requested implementation would significantly expand the MVP, point this out before adding it.

---

## Engineering Principles

Prefer:

- simple implementations;
- clear module boundaries;
- strong typing;
- explicit interfaces;
- small components/functions;
- testable business logic;
- platform-independent domain logic;
- local/private processing;
- incremental implementation.

Avoid:

- premature abstraction;
- unnecessary dependencies;
- large state-management frameworks without need;
- business logic inside UI components;
- OS-specific logic inside generic domain modules;
- speculative features;
- over-engineering.

This is a student MVP, but the code should demonstrate Software Engineering practices.

---

## TypeScript Rules

- Use TypeScript for all new frontend code.
- React components use `.tsx`.
- Non-React TypeScript modules use `.ts`.
- Avoid `any` unless there is a documented reason.
- Define shared domain types in `src/types` or the relevant feature/domain module.
- Prefer explicit props types for React components.
- Do not create duplicate types for the same domain concept.

---

## Rust / Tauri Rules

- Keep Tauri commands small.
- Move non-trivial logic out of command handlers into dedicated Rust modules.
- Use Rust for system integration, filesystem access, application scanning, launching, permissions, and other native functionality.
- Return structured errors to the frontend instead of raw panic messages.
- Do not expose unnecessary filesystem or shell capabilities to the frontend.

---

## Current UI Component Scope

The first UI implementation should contain only what is required for the MVP:

- `CommandPalette`
- reusable `Input`
- reusable `Button`
- `Spinner`
- `RecommendationItem`
- `RecommendationList`
- `InstructionPanel`
- `PermissionDialog`
- `LoadingState`
- `EmptyState`
- `ErrorState`

Use mock data while building these components.

Do not implement recommendation-engine logic as part of a UI-only task.

---

## Testing

When implementing business logic, add tests where practical.

Priority areas for testing:

- intent → capability matching;
- ranking;
- capability mapping;
- platform-independent logic;
- error handling.

UI-only work does not require exhaustive tests during the first MVP iteration, but important interactions should remain testable.

Before considering a coding task complete:

1. TypeScript should compile.
2. Rust should compile if Rust code was changed.
3. The application should start when the change affects runtime behavior.
4. Existing functionality should not be intentionally broken.

Typical development command:

```bash
npm run tauri dev
```

Typical production build:

```bash
npm run tauri build
```

---

## Git Conventions

Branch examples:

```text
feature/command-palette
feature/macos-app-scanner
fix/empty-query-validation
docs/update-readme
test/intent-engine
```

Commit titles use a simplified Conventional Commits style:

```text
type: short summary
```

Allowed/common types:

- `feat`
- `fix`
- `docs`
- `refactor`
- `test`
- `chore`
- `style`

Commits should include a title and a short description.

Example:

```text
feat: add recommendation item component

Added a reusable recommendation component with tool metadata, explanation, and action buttons.
```

Keep commits focused on one logical change.

Do not make commits unless the user explicitly asks Codex to commit changes.

---

## How to Handle Tasks

When receiving a coding task:

1. Read this file first.
2. Inspect the existing implementation before changing files.
3. Preserve the current architecture unless the task requires changing it.
4. Implement only the requested scope.
5. Avoid unrelated refactoring.
6. Reuse existing types and components when possible.
7. Do not add dependencies unless they provide clear value.
8. Run the relevant checks after implementation.
9. Explain briefly what changed and what was tested.
10. Mention any remaining limitation that directly affects the task.

When requirements are ambiguous, prefer the interpretation that keeps the MVP smaller and consistent with this document.

---

## Current Project Direction

The project should gradually evolve toward this pipeline:

```text
Natural-language query
        ↓
Intent detection
        ↓
Capability
        ↓
Installed/system tool discovery
        ↓
Explainable ranking
        ↓
Recommendation
        ↓
Open tool / show instruction
```

Optional context:

```text
Explicit screen capture
        ↓
Local OCR
        ↓
Additional intent context
```

The core research/engineering value is not the visual interface itself.

The main value is the combination of:

- intent recognition;
- platform-independent capability modelling;
- discovery of tools actually available on the device;
- explainable multi-criteria ranking;
- cross-platform adapter architecture;
- privacy-focused local processing.

Keep new implementation decisions aligned with this direction.
