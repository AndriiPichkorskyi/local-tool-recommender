# Dynamic Capability Discovery And Semantic Intent Pipeline

## Context

The first MVP intent architecture used a fixed catalog of 12 seeded
capabilities. That was useful because it made scanner, evidence, candidate
resolver, ranking, and explanation behavior testable before dynamic discovery
existed.

The fixed catalog is now treated as seed/reference knowledge, not the full
production ontology. The seeded IDs remain stable for compatibility and for the
Keyword Intent Engine baseline.

The 120-query dataset in `evaluation/intent-dataset/queries.json` remains an
evaluation/regression artifact only. It is not loaded by runtime capability
discovery, not embedded, not used as prompt examples, and not used to populate
application capability evidence.

## Motivation

Manual integration testing exposed a serious closed-set failure mode:

```text
приготувати воду -> files.archive
```

The old local-model path asked Qwen to choose from the full supported capability
set. Even with structured output and a self-reported confidence field, the model
could still choose the nearest available capability for an unrelated task.
Self-reported confidence is not calibrated and is not enough to separate
out-of-domain user requests from weak in-domain matches.

This card shifts production intent handling away from unconditional closed-set
generation and toward semantic retrieval with explicit rejection.

## Implemented Device Analysis Evolution

The dynamic path is:

```text
Detected Applications
-> Metadata / Documentation Collection
-> Bounded Local AI Capability Extraction
-> Capability Proposals
-> Canonicalization / Deduplication
-> Canonical Capability Catalog
-> Evidence-backed app capability rows
-> Capability Embeddings
```

`CapabilityExtractor` is represented by the provider trait and orchestration in
`src-tauri/src/capability_discovery.rs`.

Input is source-aware and bounded:

- detected application identity;
- one persisted `documentation_sources` row;
- bounded local text from that source;
- bounded metadata summary.

The extraction prompt tells Qwen3 1.7B to use only the provided source, avoid
general knowledge, avoid unsupported inference, keep capability descriptions
application-independent where possible, return JSON only, and not assign
persistent IDs.

The prompt uses a short per-request source alias instead of exposing long
internal SQLite source IDs to the model. After the model returns a proposal for
that alias, backend validation maps it back to the persisted
`documentation_sources.id` before writing evidence. This keeps provenance
source-linked without asking the model to echo authoritative database keys.

The model returns proposals with:

- name;
- description;
- evidence summary;
- source ID.

The backend validates source IDs, rejects unknown JSON fields such as a
model-provided persistent `id`, performs canonicalization, generates backend
IDs, and writes SQLite rows.

## Canonicalization

A proposal is not automatically a capability. It passes through:

```text
proposal
-> normalized text comparison
-> seeded/known concept aliases
-> conservative token-overlap comparison
-> semantic similarity where embeddings exist
-> reuse existing ID or create backend-owned discovered ID
```

Examples such as `OCR image`, `recognize text in image`, `extract text from
image`, and `copy text from picture` reuse the seeded `image.ocr` capability.
Weak matches are not forced to merge. If no equivalent capability is found, the
backend creates a deterministic `discovered.*` ID.

## Embeddings

The MVP uses one embedding model:

```text
qwen3-embedding:0.6b
```

Selection basis:

- local Ollama-compatible runtime;
- multilingual Qwen3 embedding family, suitable for Ukrainian and English;
- reasonably small optional model for an MVP;
- Apache-2.0 upstream license;
- integrates through Ollama `/api/embed`.

The implementation stores vectors in SQLite `capability_embeddings` as JSON
vectors keyed by capability ID, embedding model/tag, source text hash, and
update time. This avoids a vector database. The catalog is small enough for
local cosine/dot-product search in Rust.

Embeddings are generated from:

```text
canonical capability name
+
canonical capability description
```

They are recomputed only when the canonical text hash or model/tag changes.
The 120-query evaluation dataset is never embedded.

## Incremental Analysis

`documentation_analysis_state` tracks:

- documentation source ID;
- source content hash;
- extraction model;
- embedding model;
- status/error;
- analysis time;
- proposal/evidence counts.

If a source has already succeeded with the same content hash and model/tag
pair, it is skipped. A failed re-analysis records the error and preserves
previous accepted evidence.

The current implementation exposes bounded explicit analysis rather than a
large background job system. It avoids continuous filesystem monitoring and
does not run local AI over all documentation at startup.

## Query Pipeline

The production query path is now:

```text
Natural-language query
-> normalization
-> query embedding
-> semantic retrieval over canonical capabilities
-> optional Qwen3 1.7B shortlist resolver
-> capability or unknownIntent
-> Candidate Resolver
-> deterministic ranking/explanation
```

Fast path:

- high semantic score plus clear margin accepts the top capability;
- ambiguous high-relevance shortlists use Qwen3 1.7B;
- low semantic relevance returns `unknownIntent`;
- embedding/provider infrastructure failure uses the Keyword Intent Engine
  fallback.

Qwen receives only the query and the retrieved shortlist of 3-5 capability
IDs/names/descriptions. It cannot create capabilities, see application data, or
bypass OOD rejection.

## Candidate Resolution And Ranking Boundaries

Candidate Resolver still receives only a canonical capability ID. It returns
only detected local applications with persisted `capability_evidence` for that
capability.

Ranking remains deterministic. Embedding score and Qwen output do not modify
ranking score or ranking order. `local_ai_documentation` evidence contributes
through its persisted evidence confidence and provenance, not through a special
method-quality bonus.

## Current Verification Status

Deterministic unit tests cover:

- runtime discovery not depending on the 120-query dataset;
- structured extraction output and source provenance;
- rejection of model-assigned persistent IDs;
- exact/near duplicate reuse of seeded capabilities;
- backend-owned discovered capability creation;
- seeded ID stability;
- unchanged-source skip and changed-source re-analysis;
- failed extraction preserving prior evidence;
- embedding cache and invalidation;
- nearest semantic retrieval;
- low-relevance OOD rejection, including `приготувати воду`;
- shortlist-only resolver input/output;
- keyword fallback on semantic infrastructure failure;
- candidate resolver evidence requirements;
- deterministic ranking independence from semantic score.

Small explicit real local-AI smoke was run on 2026-08-11 with only
`qwen3:1.7b` for generation and `qwen3-embedding:0.6b` for embeddings. It used
three real persisted pgAdmin 4 local HTML documentation sources:

- `add_restore_point_dialog.html`;
- `backup_and_restore.html`;
- `backup_dialog.html`.

Observed document-analysis result:

- copied sources: 3;
- analyzed sources: 3;
- failed sources: 0;
- proposals: 3;
- persisted evidence records: 3;
- capabilities created: 2;
- seeded capabilities reused: 1;
- embeddings written during analysis: 2;
- elapsed document-analysis time: about 21.6 seconds.

The query smoke used 18 total queries: supported English, supported Ukrainian,
one dynamic documentation-backed PostgreSQL backup query, and six clearly
out-of-domain queries. Observed result:

- supported/dynamic in-domain queries matched: 12/12;
- out-of-domain queries returned `unknownIntent`: 6/6;
- `приготувати воду` returned `unknownIntent` and did not resolve to
  `files.archive`;
- `backup a postgres database` resolved to
  `discovered.backup_and_restore_tool` and returned one pgAdmin 4
  recommendation from persisted local documentation evidence;
- semantic fast path handled 13 queries;
- Qwen shortlist resolver handled 5 ambiguous queries;
- warm query latencies were roughly 163-1418 ms in this smoke.

This smoke is not a replacement for the later full evaluation-methodology card.

## Limitations

- Thresholds are conservative MVP constants and are not yet calibrated against a
  broad dynamic capability corpus.
- There is no proposal review UI or persistent proposal queue.
- Windows/Linux metadata/documentation extraction is not yet implemented.
- Online official documentation fallback is not implemented.
- Preview OCR can be discovered only if local persisted documentation actually
  contains explicit OCR/text-recognition support; the system does not hardcode
  Preview OCR. In the inspected runtime database, Preview had a help-book
  source identifier and Info.plist file-type metadata, but no persisted local
  documentation text explicitly stating OCR/text-recognition support.
- The closed-set local intent benchmark remains as historical research and
  compatibility code, but it is no longer the production recommendation path.
