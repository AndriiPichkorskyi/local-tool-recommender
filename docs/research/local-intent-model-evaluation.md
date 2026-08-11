# Local Intent Model Evaluation

> Status note: this document records the historical closed-set intent
> evaluation that selected `qwen3:1.7b` as the MVP generative model. The current
> production recommendation path has evolved to semantic capability retrieval
> with optional Qwen shortlist resolution; see
> `docs/research/dynamic-capability-discovery.md`. For the current repeatable
> evaluation plan, including OOD, ambiguous, dynamic-capability, and
> recommendation scenario metrics, see
> `docs/research/evaluation-methodology.md`.

## Goal

Evaluate a lightweight, fully local model path for intent detection in the
Local Tool Recommender MVP.

The model's responsibility is intentionally narrow:

```text
natural-language query -> existing capability ID or null
```

The model must not rank applications, inspect installed software, see local
paths, infer tool support, launch anything, or create new capability IDs.

## Why Local Inference

The project is local-first and privacy-focused. Intent classification can use a
local model to improve semantic matching for English and Ukrainian wording
without sending user queries, installed application lists, filesystem paths, or
device-analysis data to a remote inference service.

Network access may be used only for explicit installation or model download.
After the runtime and selected model are provisioned, normal intent inference is
local through the user's Ollama service.

## Why Ollama First

Ollama was selected as the first MVP runtime because it already provides:

- local model storage outside the Git repository;
- reuse of models already installed on the user's machine;
- a local HTTP API for model listing, generation, model pull, version, and
  running-model status;
- a cross-platform user-managed runtime;
- a simpler MVP implementation than building a custom model downloader and
  llama.cpp/GGUF runtime now.

Trade-off: Ollama is an optional external local-runtime dependency. The app
must remain useful without it through the Keyword Intent Engine.

## Provider Abstraction

The implementation uses a provider boundary:

```text
LocalModelProvider
├── OllamaProvider        implemented
└── ManagedGgufProvider   planned, not implemented
```

The future provider may manage app-owned GGUF artifacts, direct model download,
and llama.cpp/local runtime integration. This card does not implement direct
Hugging Face download, a GGUF picker, llama.cpp integration, cloud inference,
RAG, embeddings, or model fine-tuning.

## Authoritative Sources

- Ollama generate API and structured `format` schema:
  https://docs.ollama.com/api/generate
- Ollama local model listing:
  https://docs.ollama.com/api/tags
- Ollama model pull API:
  https://docs.ollama.com/api/pull
- Ollama running-model status:
  https://docs.ollama.com/api/ps
- Ollama download page:
  https://ollama.com/download
- Qwen3 model family and tags:
  https://ollama.com/library/qwen3
- Qwen3 0.6B tag:
  https://ollama.com/library/qwen3:0.6b
- Qwen3 1.7B tag:
  https://ollama.com/library/qwen3:1.7b
- Gemma3 model family:
  https://ollama.com/library/gemma3
- Gemma3 1B tag:
  https://ollama.com/library/gemma3:1b
- Gemma3 270M tag:
  https://ollama.com/library/gemma3:270m

Qwen3 tags are published with Apache License 2.0. Gemma3 tags are published
under the Gemma Terms of Use.

## Candidate Models

| Model         | Role               | Source size | Local observed size | License            | Notes                             |
| ------------- | ------------------ | ----------: | ------------------: | ------------------ | --------------------------------- |
| `qwen3:0.6b`  | evaluated          |      523 MB |   522,653,767 bytes | Apache-2.0         | Smallest Qwen3 candidate.         |
| `qwen3:1.7b`  | selected default   |      1.4 GB | 1,359,293,444 bytes | Apache-2.0         | Best measured bilingual accuracy. |
| `gemma3:1b`   | evaluated          |      815 MB |   815,319,791 bytes | Gemma Terms of Use | Mid-size Gemma candidate.         |
| `gemma3:270m` | optional reference |      292 MB |   291,554,930 bytes | Gemma Terms of Use | Extreme lightweight reference.    |

The model artifact is not committed to Git and is not bundled into the
repository. Ollama owns local model storage and lifecycle for the MVP.

## Benchmark Environment

- Date: 2026-08-11.
- Machine: MacBook Air, Apple M3.
- OS: macOS/Darwin 25.5.0, arm64.
- Ollama: 0.23.3-rc1.
- Ollama compute reported by runtime: Metal, Apple M3, 11.8 GiB available.
- Dataset: `evaluation/intent-dataset/queries.json`.
- Dataset size: 120 labeled queries, 60 English and 60 Ukrainian, 10 per
  supported capability.

## Methodology

Command:

```bash
LOCAL_INTENT_BENCH_PULL=1 cargo test --manifest-path src-tauri/Cargo.toml ollama_local_intent_model_benchmark_report -- --ignored --nocapture
```

The benchmark runner is ignored by default and is not part of ordinary unit
tests. With `LOCAL_INTENT_BENCH_PULL=1`, missing evaluated models are pulled
through the Ollama provider API.

Rules:

- The 120-query dataset was not changed.
- The same prompt/schema semantics were used for all model candidates.
- No candidate received model-specific prompt tuning after failures.
- Evaluation queries were not copied into the prompt.
- The prompt included only original/normalized query text, detected query
  language, and supported capability IDs/names/descriptions from the seeded
  catalog.
- Detected applications, application paths, evidence, ranking scores, launch
  data, and device-analysis details were not sent to the model.
- Generation requested structured JSON with `capabilityId`, `confidence`, and
  `alternatives`.
- Application code still validates the returned capability IDs after schema
  generation.
- Local model classification timeout: 12 seconds per request.

## Results

| Engine/model     | Correct | Accuracy |    EN |    UK | Invalid JSON/output | Request failures/timeouts | Median ms | Mean ms | P95 ms | First load ms | Observed memory/VRAM |
| ---------------- | ------: | -------: | ----: | ----: | ------------------: | ------------------------: | --------: | ------: | -----: | ------------: | -------------------: |
| Keyword baseline | 120/120 |    1.000 | 60/60 | 60/60 |                   0 |                         0 |       n/a |     n/a |    n/a |           n/a |                  n/a |
| `qwen3:0.6b`     |  45/120 |    0.375 | 26/60 | 19/60 |                   2 |                        24 |      2288 | 2347.77 |   3045 |        192.34 |        1,028,598,816 |
| `qwen3:1.7b`     |  91/120 |    0.758 | 44/60 | 47/60 |                   0 |                        25 |      2857 | 3004.31 |   4279 |        228.41 |        1,886,009,376 |
| `gemma3:1b`      |  53/120 |    0.442 | 27/60 | 26/60 |                   0 |                        26 |      2899 | 3127.85 |   4572 |        340.07 |        1,231,971,616 |
| `gemma3:270m`    |   8/120 |    0.067 |  5/60 |  3/60 |                  34 |                        26 |      3663 | 4339.00 |   7319 |        131.22 |          518,857,248 |

The model accuracy table is raw model-only accuracy. Production runtime is
hybrid: provider unavailability, missing model, timeout, malformed response,
and invalid primary capability ID fall back to the Keyword Intent Engine.

### Confusion Summary

`qwen3:0.6b` was not viable. It over-selected `system.info`, especially for
PDF, file, video, and image conversion tasks, and timed out on screen
capture/record examples in the final post-threshold run.

`qwen3:1.7b` was the strongest candidate. Its main issue was timeout behavior
on screen-capture and screen-record examples, plus several image OCR timeouts.
Its non-timeout confusions were limited: small archive/rename and video/image
conversion mixups.

`gemma3:1b` underperformed and had timeout failures on screen capture/record
and image OCR examples. It also confused several non-archive tasks with
archive/file tasks.

`gemma3:270m` was not viable for this closed-set bilingual task. It produced
many invalid/unknown outcomes, timed out on screen tasks, and defaulted heavily
toward archive-like output.

## Selected Default

Recommended local model: `qwen3:1.7b`.

Rationale:

- highest Ukrainian accuracy: 47/60;
- highest English accuracy: 44/60;
- highest overall raw local-model accuracy: 91/120;
- valid structured JSON for successful requests;
- acceptable artifact size for an optional MVP model: about 1.4 GB;
- observed loaded memory/VRAM about 1.89 GB;
- slower than the smaller model but still bounded by the 12-second timeout and
  recoverable through keyword fallback.

The selected model does not replace the Keyword Intent Engine. It is an
optional first attempt. Keyword fallback remains required for reliability and
continues to be the deterministic baseline.

## Confidence Semantics

The model returns a `confidence` field because the JSON schema asks for one.
This is an uncalibrated model-reported score, not a statistical probability.
The current implementation must present it as match strength, not as a
probability of correctness.

For runtime safety, non-null model matches below the shared known-intent
threshold of `0.55` are not accepted as validated capability results and fall
back to the Keyword Intent Engine. A model-provided `null` capability remains a
valid local-model unknown intent.

Ollama can expose generation durations and optional logprob fields, but this
MVP benchmark did not implement calibrated probability estimation from
logprobs.

## Integration Decision

Use `qwen3:1.7b` as the recommended Ollama model for local model intent
classification. Keep the Keyword Intent Engine as:

- runtime fallback;
- deterministic baseline;
- evaluation baseline;
- recovery path for absent Ollama, missing model, timeout, malformed output,
  invalid capability IDs, low-confidence non-null model matches, and provider
  errors.

The Recommendation Pipeline, Candidate Resolver, Ranking Engine, and
Explanation Generator remain downstream of a validated capability ID and are
not coupled to Ollama.

## Limitations

- The current 120-query dataset is intentionally small and already easy for the
  keyword baseline. Do not claim general model quality from this benchmark.
- The benchmark did not evaluate harder paraphrases, typos, mixed-language
  queries, ambiguous tasks, or out-of-scope adversarial queries.
- The prompt was kept stable across candidates and was not tuned after seeing
  failures.
- The measured `qwen3:1.7b` timeout pattern suggests future work should
  investigate prompt length, model options, context/template effects, and
  timeout tuning before making Local AI feel primary in the UI.
- The app does not install Ollama, run remote installation scripts, request
  sudo/admin privileges, or silently download models on startup.
