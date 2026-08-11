# Intent Engine Comparison

## Goal

Compare the deterministic Keyword Intent Engine with the then-current production semantic/local intent pipeline for the Local Tool Recommender MVP. This report measures intent classification only; recommendation Top-1/Top-3 ranking is out of scope.

## Compared Systems

- Keyword Engine: deterministic rule/example engine over the seeded MVP capability ontology.
- Semantic/local pipeline: query normalization, `qwen3-embedding:0.6b` query embedding, semantic retrieval over canonical capability embeddings, optional `qwen3:1.7b` shortlist resolution, and existing Keyword fallback on provider failure.

The obsolete unconditional closed-set Qwen classifier was not evaluated as the production architecture.

## Evaluation Datasets

- Supported: `evaluation/intent-dataset/queries.json`, 120 immutable supported queries, 60 English and 60 Ukrainian, 10 for each of 12 seeded MVP capabilities.
- OOD: `evaluation/intent-ood/queries.json`, 24 unsupported queries.
- Ambiguous: `evaluation/intent-ambiguous/queries.json`, 12 ambiguous queries with `acceptableCapabilityIds` and `allowUnknown`.

Evaluation fixtures are not runtime knowledge. They are read only by test/evaluation runners and are not loaded into production prompts, keyword rules, capability embeddings, detected applications, or recommendation data.

## Environment

- Evaluation date: 2026-08-11
- Git commit: `cf15b6fb3b50bbdbb479bb176b7fb42477a3ae97`
- Working tree: dirty
- OS/arch: macos / aarch64
- System: Darwin MacBook-Air-Andrij.local 25.5.0 Darwin Kernel Version 25.5.0: Tue Jun 9 22:19:21 PDT 2026; root:xnu-12377.121.10~1/RELEASE_ARM64_T8122 arm64
- Hardware: Apple M3
- SQLite schema version: 8
- Ollama version: 0.23.3-rc1

## Models Runtime

- Generative model: `qwen3:1.7b`
- Embedding model: `qwen3-embedding:0.6b`
- Semantic thresholds: top_k=5, min_score=0.46, fast_path_score=0.68, clear_margin=0.08
- Warm-up: Provider/model warm-up performed before scored semantic/local samples; scored latency excludes model download, installation, device scan, and documentation extraction.
- Warm-up observations: provider_status=24 ms, embedding_index=1782 ms, qwen_resolver=3058 ms, cached_embeddings=0, embeddings_written=12

## Methodology Reference

The comparison follows `docs/research/evaluation-methodology.md`. Metrics use exact supported capability matches, OOD rejection, ambiguous acceptable-result semantics, confusion counts, and nearest-rank p95 latency. A methodology detail made explicit here: result files are split into supported/OOD/ambiguous JSON files for this engine comparison while preserving the same metric semantics.

## Comparative Results

| Metric                           |       Keyword Engine |                                           Semantic/local pipeline |
| -------------------------------- | -------------------: | ----------------------------------------------------------------: |
| Supported accuracy               |      120/120 (1.000) |                                                   106/120 (0.883) |
| Ukrainian accuracy               |        60/60 (1.000) |                                                     49/60 (0.817) |
| English accuracy                 |        60/60 (1.000) |                                                     57/60 (0.950) |
| Macro capability accuracy        |                1.000 |                                                             0.883 |
| OOD rejection accuracy           |        24/24 (1.000) |                                                     24/24 (1.000) |
| OOD false-positive rate          |         0/24 (0.000) |                                                      0/24 (0.000) |
| Ambiguous acceptable-result rate |        12/12 (1.000) |                                                     12/12 (1.000) |
| Mean latency                     |             0.000 ms |                                                       1326.292 ms |
| Median latency                   |                 0 ms |                                                           1166 ms |
| p95 latency                      |                 0 ms |                                                           3365 ms |
| Local-model memory               | N/A / no LLM weights | Ollama reported combined memory 3315477184, combined VRAM unknown |

## Per-Capability Supported Results

| Capability           | Keyword Engine | Semantic/local pipeline |
| -------------------- | -------------: | ----------------------: |
| `files.archive`      |  10/10 (1.000) |           10/10 (1.000) |
| `files.batch_rename` |  10/10 (1.000) |            7/10 (0.700) |
| `image.convert`      |  10/10 (1.000) |           10/10 (1.000) |
| `image.ocr`          |  10/10 (1.000) |           10/10 (1.000) |
| `image.resize`       |  10/10 (1.000) |            9/10 (0.900) |
| `pdf.merge`          |  10/10 (1.000) |           10/10 (1.000) |
| `pdf.split`          |  10/10 (1.000) |           10/10 (1.000) |
| `screen.capture`     |  10/10 (1.000) |            8/10 (0.800) |
| `screen.record`      |  10/10 (1.000) |            8/10 (0.800) |
| `system.info`        |  10/10 (1.000) |            7/10 (0.700) |
| `video.compress`     |  10/10 (1.000) |            8/10 (0.800) |
| `video.convert`      |  10/10 (1.000) |            9/10 (0.900) |

## OOD Results

- Keyword OOD rejection: 24/24 (1.000); false positives: 0.
- Semantic/local OOD rejection: 24/24 (1.000); false positives: 0.
- Keyword lexically misleading false positives: 0/7.
- Semantic/local lexically misleading false positives: 0/7.

`приготувати воду` result:

- Keyword Engine: Приготувати воду для чаю -> unknownIntent via keyword
- Semantic/local pipeline: Приготувати воду для чаю -> unknownIntent via semantic

## Ambiguous Results

- Keyword acceptable results: 12/12 (1.000); EN 6/6, UK 6/6.
- Semantic/local acceptable results: 12/12 (1.000); EN 6/6, UK 6/6.

Cases where engines differed:

- `ambiguous-en-image-001` (en) keyword=unknownIntent acceptable=Some(true); semantic=image.resize acceptable=Some(true)
- `ambiguous-en-video-001` (en) keyword=unknownIntent acceptable=Some(true); semantic=video.compress acceptable=Some(true)
- `ambiguous-en-pdf-001` (en) keyword=unknownIntent acceptable=Some(true); semantic=pdf.merge acceptable=Some(true)
- `ambiguous-en-files-001` (en) keyword=unknownIntent acceptable=Some(true); semantic=files.archive acceptable=Some(true)
- `ambiguous-en-image-text-001` (en) keyword=unknownIntent acceptable=Some(true); semantic=image.ocr acceptable=Some(true)
- `ambiguous-uk-image-001` (uk) keyword=unknownIntent acceptable=Some(true); semantic=image.resize acceptable=Some(true)
- `ambiguous-uk-video-001` (uk) keyword=unknownIntent acceptable=Some(true); semantic=video.compress acceptable=Some(true)
- `ambiguous-uk-image-text-001` (uk) keyword=unknownIntent acceptable=Some(true); semantic=image.ocr acceptable=Some(true)

## Latency

Latency was measured from normalized query to final intent result. It excludes model installation, model download, documentation extraction, and device scanning.

- Keyword supported latency: samples=120, mean=0.000 ms, median=0 ms, p95=0 ms, min=0 ms, max=0 ms.
- Semantic/local supported latency: samples=120, mean=1326.292 ms, median=1166 ms, p95=3365 ms, min=150 ms, max=5662 ms.
- Semantic fast-path supported latency: samples=38, mean=389.553 ms, median=307 ms, p95=830 ms, min=156 ms, max=1345 ms.
- Semantic + Qwen supported latency: samples=80, mean=1799.875 ms, median=1482 ms, p95=3746 ms, min=701 ms, max=5662 ms.

## Memory

Ollama /api/tags artifact size and /api/ps running-model size/size_vram; these are Ollama-reported model memory/VRAM observations, not exact process RSS.

- Embedding model artifact size: 639150858
- Embedding running memory: 1429467808, VRAM: unknown
- Qwen model artifact size: 1359293444
- Qwen running memory: 1886009376, VRAM: unknown
- Observed combined running memory: 3315477184, VRAM: unknown

## Error Analysis

Supported errors:

- `intent-uk-screen-capture-003` uk expected=screen.capture predicted=screen.record engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-uk-screen-capture-005` uk expected=screen.capture predicted=screen.record engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-uk-screen-record-003` uk expected=screen.record predicted=unknownIntent engine=Semantic/local pipeline method=semanticShortlistResolver category=false_rejection
- `intent-uk-screen-record-004` uk expected=screen.record predicted=screen.capture engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-uk-image-resize-002` uk expected=image.resize predicted=screen.capture engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-en-video-compress-004` en expected=video.compress predicted=files.archive engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-uk-video-compress-002` uk expected=video.compress predicted=video.convert engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-uk-video-convert-004` uk expected=video.convert predicted=screen.record engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-en-files-batch-rename-002` en expected=files.batch_rename predicted=files.archive engine=Semantic/local pipeline method=semanticShortlistResolver category=resolver_disagreement
- `intent-uk-files-batch-rename-004` uk expected=files.batch_rename predicted=unknownIntent engine=Semantic/local pipeline method=semanticShortlistResolver category=false_rejection
- `intent-uk-files-batch-rename-005` uk expected=files.batch_rename predicted=unknownIntent engine=Semantic/local pipeline method=semantic category=semantic_threshold_failure
- `intent-en-system-info-003` en expected=system.info predicted=unknownIntent engine=Semantic/local pipeline method=semanticShortlistResolver category=false_rejection
- `intent-uk-system-info-003` uk expected=system.info predicted=unknownIntent engine=Semantic/local pipeline method=semantic category=semantic_threshold_failure
- `intent-uk-system-info-004` uk expected=system.info predicted=unknownIntent engine=Semantic/local pipeline method=semanticShortlistResolver category=false_rejection

OOD false positives:

None.

## Semantic Path Counts

Across supported, OOD, and ambiguous datasets:

- Semantic fast-path matched count: 40
- Qwen shortlist resolver call count: 97
- Keyword fallback count: 0
- Unknown intent count: 32

For the Keyword Engine, unknown intent count across the same datasets was 34; it never loaded local model weights.

## Engineering Trade-Offs

Measured facts show the Keyword Engine is extremely fast and deterministic on the seeded ontology. Its strongest role is as a low-resource baseline and reliability fallback for known MVP phrasing and provider failure cases.

Measured facts show the semantic/local pipeline can use semantic retrieval and Qwen shortlist resolution without delegating final recommendations to an LLM. Its role is broader intent coverage, OOD handling through semantic relevance, and support for dynamic capability discovery. The trade-off is higher latency and Ollama-reported local model memory/VRAM usage.

Dynamic capability support is semantic-only capability coverage. It is not counted as a Keyword Engine accuracy failure because the Keyword Engine is intentionally limited to the seeded MVP ontology.

## Final Conclusion

Prefer semantic/local intent when the system needs paraphrase tolerance, dynamic capabilities, or semantic OOD rejection and when the local Ollama runtime is available. Retain the Keyword Engine because it is deterministic, fast, model-free, and provides a recovery path when embeddings or Qwen are unavailable or fail.

## Follow-Up Engineering Decision

The comparison above measured the semantic-first production architecture that existed at the time of the run. Those historical measurements are preserved unchanged.

The measured trade-off motivates a production routing change: use the deterministic Keyword Engine first for the original seeded MVP capability ontology, then invoke semantic retrieval only when keyword classification returns unknown. Accepted seeded keyword matches now take a `keywordFastPath` route directly to the Candidate Resolver. Semantic retrieval remains in production as the extension path for dynamically discovered capabilities and uncovered paraphrases, and Qwen3 1.7B remains limited to ambiguous semantic shortlists.

This decision uses the cheapest reliable mechanism first. The Keyword Engine had stronger seeded-domain accuracy in this controlled comparison, avoided local model latency, avoided the roughly 3.32 GB Ollama-reported combined model memory observed here, and avoided the high semantic-first Qwen resolver call count. Semantic/local inference is still justified where the fixed keyword ontology is insufficient.

## Limitations

- This is one measured run on one local machine.
- The OOD and ambiguous datasets are intentionally small.
- Thresholds, prompts, keyword rules, models, and ranking were not tuned during this evaluation.
- The report measures intent classification only, not recommendation ranking quality.
- Ollama memory values are runtime-reported model size/VRAM observations, not exact process RSS.
