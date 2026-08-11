# Intent Evaluation Dataset

This directory contains labeled natural-language queries for evaluating future
intent-detection implementations. It is an evaluation fixture, not runtime
application data, user query history, or recommendation data.

## Schema

`queries.json` is a JSON array. Each record has:

- `id`: stable unique fixture ID.
- `language`: `en` or `uk`.
- `query`: natural-language user request.
- `capabilityId`: exactly one capability ID from the current seeded capability
  catalog.

The labels evaluate only:

```text
query -> capability
```

They do not encode expected applications, ranking, launch behavior, or
instructions.

## Usage

Use this dataset for offline evaluation of future keyword and local-model intent
detectors. Do not make production intent detection depend on this file, and do
not copy exact dataset strings into keyword rules.

## Scope

This fixture intentionally remains the original positive supported-intent set:

- 120 supported in-domain queries.
- 60 English and 60 Ukrainian queries.
- 10 queries for each of the 12 seeded MVP capabilities.

It does not evaluate out-of-domain rejection, ambiguous queries, dynamically
discovered capabilities, application evidence, recommendation ranking,
explanation quality, launch behavior, or generalization beyond the seeded
capability subset.
