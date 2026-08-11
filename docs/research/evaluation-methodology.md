# Evaluation Methodology

## Goal

This document defines a reproducible methodology for evaluating the Local Tool
Recommender without mixing evaluation data into runtime knowledge.

The methodology covers:

- intent detection;
- semantic capability retrieval;
- out-of-domain rejection;
- ambiguous query handling;
- dynamic capability discovery;
- recommendation quality;
- platform/local filtering;
- evidence consistency;
- ranking and explanation traceability;
- latency and reproducibility.

It does not publish final comparative results. It defines how later evaluation
runs should be performed and reported.

## Terminology

- Runtime knowledge: data used by the application while serving a real user,
  including seeded capabilities, detected applications, persisted metadata,
  documentation, local-AI extracted capability evidence, and SQLite embeddings.
- Evaluation data: offline fixtures used only to score behavior. Evaluation
  data must not be loaded into runtime prompts, runtime capabilities, runtime
  embeddings, keyword rules, application evidence, or dynamic discovery.
- Intent prediction: either a canonical `capabilityId` or `unknownIntent`.
- Supported query: a query whose expected result is one seeded capability ID.
- OOD query: an unsupported query whose expected result is `unknownIntent`.
- Ambiguous query: a query where several capabilities or abstention can be
  reasonable.
- Recommendation scenario: a frozen device-state fixture evaluated after intent
  has already resolved to a capability.

## Negative Result Semantics

End-to-end recommendation evaluation must keep intent recognition separate from
local application availability.

`unknownIntent` means the system could not identify a sufficiently relevant
supported capability after keyword routing and any available semantic checks.
For example, `приготувати воду` should remain unknown and must not be coerced
to `files.archive` or any other nearby local-tool capability.

`noCandidates` means the intent was understood and a canonical capability was
accepted, but the Candidate Resolver found no detected local application with
persisted evidence for that capability. For example, `image.ocr` can be a valid
understood capability even when the current device has zero eligible local tools
with confirmed OCR evidence. This is a recommendation availability result, not
an intent failure, and it must not trigger semantic reinterpretation.

`semanticUnavailable` means the seeded Keyword Engine could not resolve the
query and optional Local AI semantic infrastructure could not complete. This is
different from both OOD rejection and no local candidate availability: the
system could not perform the semantic check needed to decide whether a
keyword-miss query maps to a supported capability.

## Datasets

The current evaluation fixtures are:

- `evaluation/intent-dataset/queries.json`;
- `evaluation/intent-ood/queries.json`;
- `evaluation/intent-ambiguous/queries.json`;
- `evaluation/dynamic-capability-scenarios/scenarios.json`;
- `evaluation/recommendation-scenarios/scenarios.json`.

The original 120-query dataset is unchanged and remains the positive reference
set for the original seeded MVP capability subset:

- 120 supported in-domain queries;
- 60 English and 60 Ukrainian queries;
- 10 examples for each of the 12 seeded capabilities.

It evaluates only:

```text
query -> expected seeded capability
```

It does not evaluate OOD rejection, ambiguous queries, dynamically discovered
capabilities, application evidence, ranking, launch behavior, or explanation
quality. A high score on this dataset must not be described as proof of general
language understanding.

The OOD and ambiguous datasets are separate by design. They must not be merged
into exact-match supported accuracy.

## Supported Intent Accuracy

Supported in-domain accuracy is evaluated on
`evaluation/intent-dataset/queries.json`.

Formula:

```text
Supported Accuracy =
correct exact capability predictions / 120
```

A prediction is correct only when:

```text
predicted capabilityId == expected capabilityId
```

Unknown predictions and wrong capability IDs are failures for this metric.

Also report:

- English supported accuracy: correct English predictions / 60;
- Ukrainian supported accuracy: correct Ukrainian predictions / 60;
- per-capability accuracy: correct predictions for capability / 10;
- macro-average: mean of the 12 per-capability accuracies;
- confusion counts: `(expectedCapabilityId, predictedCapabilityId)` for wrong
  predictions, using `unknownIntent` as the predicted label for abstentions.

Do not edit the 120 examples or expected labels to improve current results.

## OOD Methodology

OOD evaluation uses `evaluation/intent-ood/queries.json`.

Expected output for every OOD record:

```text
unknownIntent
```

Formula:

```text
OOD Rejection Accuracy =
OOD queries returning unknownIntent / all OOD queries
```

Formula:

```text
OOD False-Positive Rate =
OOD queries mapped to any capability / all OOD queries
```

Also report:

- English OOD rejection accuracy;
- Ukrainian OOD rejection accuracy;
- lexically misleading negative false-positive rate.

This metric must explicitly capture regressions such as:

```text
приготувати воду -> files.archive
```

OOD examples must not be used as prompt examples, keyword-rule sources,
dynamic-discovery input, or threshold tuning data in the same run being
reported.

## Ambiguous Query Methodology

Ambiguous evaluation uses `evaluation/intent-ambiguous/queries.json`.

Do not score these cases with exact single-label accuracy.

Formula:

```text
Acceptable Result Rate =
acceptable predictions / all ambiguous queries
```

A prediction is acceptable when either:

```text
predicted capabilityId is in acceptableCapabilityIds
```

or:

```text
prediction is unknownIntent and allowUnknown == true
```

Also report ambiguous outcomes grouped by `category`. Manual analysis should
explain whether the ambiguity is due to underspecified wording, overlapping
operations, or missing product scope.

## Keyword Versus Semantic/Local Comparison

Keyword Engine and semantic/local-model intent can be directly compared only on
a common evaluation domain.

For the original 120-query dataset, the common domain is the 12 seeded MVP
capabilities. Do not compare Keyword Engine against dynamically discovered
capabilities it was never designed to know.

Fair comparison rules:

- use the same normalized query text;
- use the same expected labels;
- use the same seeded capability subset when scoring exact accuracy;
- do not expose evaluation examples to either runtime path as prompt examples
  or rules;
- report provider/model failures separately from wrong labels;
- report OOD and ambiguous results separately from supported exact accuracy.

The historical closed-set benchmark in
`docs/research/local-intent-model-evaluation.md` selected `qwen3:1.7b` as the
generative model. It did not prove that Qwen outperformed the Keyword Engine on
the positive 120-query set, and it did not evaluate OOD behavior.

## Dynamic Capability Evaluation

Dynamic capabilities require scenario-based evaluation, not the 120-query
positive dataset.

Fixture format:

```text
application documentation fixture
-> expected discovered semantic capability or seeded reuse
-> evidence source
-> representative user queries
-> unrelated rejection queries
```

Evaluation should verify:

1. the bounded extractor returns structured proposals;
2. accepted proposals retain source provenance;
3. equivalent proposals reuse seeded or existing canonical capabilities;
4. unrelated proposals may create backend-owned `discovered.*` capabilities;
5. semantic retrieval returns the expected capability for representative
   queries;
6. unrelated queries do not retrieve it above the acceptance threshold.

Dynamic capability fixtures must not be used as runtime documentation for real
users or as prompt examples for production extraction.

## Recommendation Scenarios

Recommendation quality cannot be evaluated with query text alone because it
depends on platform, detected applications, catalog metadata, evidence, and
ranking factors.

Use frozen scenarios from
`evaluation/recommendation-scenarios/scenarios.json`.

Each scenario freezes:

- platform;
- selected `capabilityId`;
- catalog application facts needed by ranking;
- detected applications;
- persisted capability evidence;
- acceptable expected applications;
- optional expected primary applications.

The recommended scoring path is:

```text
frozen scenario capabilityId
-> Candidate Resolver
-> Ranking Engine
-> Explanation Generator
-> metrics
```

Intent errors should be evaluated separately. End-to-end recommendation tests
may additionally include query text, but failure analysis must separate intent
failure from recommendation failure.

## Top-1 Accuracy

Top-1 success:

```text
first ranked recommendation is in expectedPrimaryApplicationIds
```

If `expectedPrimaryApplicationIds` is empty or omitted, use
`expectedAcceptableApplicationIds`.

Formula:

```text
Top-1 Accuracy =
scenarios with acceptable first recommendation / scored recommendation scenarios
```

Scenarios with no eligible local candidate should be tracked separately and not
silently counted as ranking failures unless the scenario expected a candidate.

## Top-3 Accuracy

Top-3 success:

```text
at least one expectedAcceptableApplicationIds entry appears among returned top 3
```

Formula:

```text
Top-3 Accuracy =
scenarios with acceptable tool in top 3 / scored recommendation scenarios
```

If fewer than three eligible candidates exist, evaluate only returned
candidates. Do not invent missing alternatives.

## Platform And Local Filtering Correctness

Filtering correctness is a functional invariant.

For every returned recommendation verify:

- the application is detected in the frozen scenario;
- the application platform equals the scenario platform;
- the application has persisted evidence for the selected capability;
- curated-only uninstalled tools are excluded;
- applications from other platforms are excluded.

Formula:

```text
Filtering Correctness =
valid returned candidates / all returned candidates
```

The target should normally be 100%. Any invalid recommendation is a functional
defect.

## Capability Evidence Consistency

For every recommendation verify:

```text
recommended detected application
-> persisted capability_evidence
-> selected canonical capability
```

A recommendation fails evidence consistency if it is returned only because of
name similarity, model knowledge, unsupported inference, semantic similarity, or
application metadata that did not become persisted evidence.

Formula:

```text
Evidence Consistency =
recommendations with matching persisted evidence / all recommendations
```

The target should normally be 100%.

## Ranking And Explanation Traceability

Avoid subjective explanation scores.

A recommendation is traceable when:

1. every displayed reason maps to persisted evidence or a ranking factor;
2. no unsupported reason is displayed;
3. ranking factors reproduce the ranking score according to the ranking
   formula;
4. ordering and tie-breaking are deterministic for the same inputs;
5. explanation text does not present scores as statistical probability.

Formula:

```text
Explanation Traceability Rate =
traceable recommendations / all evaluated recommendations
```

The target should normally be 100%.

## Latency Methodology

Normal recommendation latency measures:

```text
query submitted -> RecommendationPipelineResult returned
```

Do not include:

- Ollama installation;
- model download;
- first full device scan;
- documentation discovery;
- background capability extraction.

Report separately:

- keyword fast-path latency;
- recoverable `semanticUnavailable` latency after keyword miss and
  semantic/local infrastructure failure;
- keyword fallback latency where legacy or compatibility paths still exercise
  it;
- semantic fast-path latency;
- semantic plus Qwen shortlist resolver latency;
- complete recommendation latency;
- cold model load latency;
- warm interactive latency.

Use median and p95 when enough repetitions are available. A single timing is an
observation, not a statistically representative benchmark.

Record hardware and environment because latency is hardware-specific.

## Reproducibility Metadata

Every real evaluation run should record:

- timestamp/date;
- git commit or working-tree identifier;
- operating system and version;
- hardware/CPU/accelerator details;
- app schema version;
- dataset paths and hashes;
- model names/tags;
- embedding model tag;
- relevant semantic thresholds;
- whether models were warm or cold;
- number of repeated runs for latency metrics;
- whether the working tree was clean.

Store this metadata in the evaluation report, not the application database.

## Evaluation Outputs

Preferred output layout:

```text
evaluation/results/<run-id>/
intent-results.json
recommendation-results.json
summary.md
```

Intent-engine comparison runs may split intent results by dataset while keeping
the same metric semantics:

```text
evaluation/results/<run-id>/
supported-results.json
ood-results.json
ambiguous-results.json
comparison-summary.json
summary.md
```

Machine-readable JSON/CSV should contain per-case outcomes and enough metadata
to reproduce aggregate metrics. The Markdown summary should contain aggregate
tables and error analysis.

Small curated fixtures should be committed. Large repetitive run outputs,
hardware-specific latency logs, and exploratory benchmark artifacts should
usually stay local unless a card explicitly asks to publish them.

## Intent Error Analysis

For every incorrect intent result record:

- `wrong_related_capability`;
- `ood_false_positive`;
- `false_rejection`;
- `ambiguous_query`;
- `language_specific_failure`;
- `semantic_threshold_failure`;
- `resolver_disagreement`;
- `provider_failure`;
- `invalid_model_output`.

Keep categories simple enough to summarize in a diploma confusion/error table.

## Recommendation Failure Analysis

For every recommendation failure record one or more causes:

- `intent_error`;
- `missing_capability_discovery`;
- `missing_application_evidence`;
- `filtering_error`;
- `ranking_error`;
- `explanation_error`;
- `no_local_eligible_tool`.

Do not attribute all end-to-end failures to the intent engine. Recommendation
quality depends on the whole chain.

## Ordinary Checks

Ordinary checks:

```bash
cargo test
npm run check
```

must not:

- invoke real Ollama models;
- run 120 real LLM queries;
- download models;
- perform full-device AI analysis;
- depend on the developer's live macOS installation for objective scoring.

Use deterministic fixtures and mocks. Full real-model evaluation must remain an
explicit ignored test or dedicated evaluation command.

The explicit real intent-engine comparison runner is
`intent_engine_comparison::real_ollama_intent_engine_comparison_report`; it is
ignored by normal Rust tests and must be invoked intentionally.

## Methodology Validation

The repository includes a small deterministic methodology-validation test set.
It validates fixture schemas, computes metric formulas, and scores frozen
recommendation scenarios without calling real local models.

This validation demonstrates that the methodology can be executed; it is not
the final evaluation study.

## Limitations

- The OOD and ambiguous sets are intentionally small and should be expanded only
  in a dedicated evaluation-data card.
- Semantic thresholds are not calibrated by this methodology card.
- Ranking weights are not tuned by this methodology card.
- Dynamic capability scenarios are representative fixtures, not a broad
  application benchmark.
- Real-device smoke is supplementary and not a substitute for frozen fixtures.
