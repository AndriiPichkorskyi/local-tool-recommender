# Intent Evaluation Dataset

This directory contains labeled natural-language queries for evaluating future
intent-detection implementations. It is an evaluation fixture, not runtime
application data, user query history, or recommendation data.

## Schema

`queries.json` is a JSON array. Each record has:

- `id`: stable unique fixture ID.
- `language`: `en` or `uk`.
- `query`: natural-language user request.
- exactly one of:
  - `capabilityId`: a capability ID from the current seeded capability
    catalog, for queries a capability exists for; or
  - `expectedApplicationIdentifier`: the stable bundle identifier
    (`DetectedApplicationRecord.identifier`, e.g.
    `com.apple.QuickTimePlayerX`) of an application whose document or
    application-metadata evidence should answer the query, for queries with
    no matching capability in the seeded catalog.

Records with `capabilityId` evaluate:

```text
query -> capability
```

Records with `expectedApplicationIdentifier` evaluate:

```text
query -> hybrid retrieval finds this application's document/metadata evidence
```

Neither ground truth encodes ranking, launch behavior, or instructions.

## Usage

Use this dataset for offline evaluation of future keyword and local-model intent
detectors, and of hybrid retrieval (`hybrid_retrieval::hybrid_retrieve`). Do not
make production intent detection depend on this file, and do not copy exact
dataset strings into keyword rules.

## Scope

The original positive supported-intent set (`intent-en-*` / `intent-uk-*`
record ids) is immutable:

- 120 supported in-domain queries.
- 60 English and 60 Ukrainian queries.
- 10 queries for each of the 12 seeded MVP capabilities.

Phase 2a §2.5 (`docs/week5-phase2a-brief.md`) added a small, separately-ided
`intent-doc-*` extension: single-token noun queries that have no capability in
the seeded catalog (e.g. `мікрофон`) or whose bare noun form does not cleanly
map to one specific seeded capability (e.g. `pdf`, ambiguous between
`pdf.merge`/`pdf.split`), used to regression-test that hybrid retrieval
(§2.2-§2.3) still returns something useful for them. Consumers that assert
the original dataset's exact counts (120 records, 60/60 by language, 10 per
capability) filter these out by id prefix; see
`docs/research/phase2a-recall-at-5.md` for recall@5 measured before and
after this extension.

Beyond that, this fixture does not evaluate out-of-domain rejection,
ambiguous queries, dynamically discovered capabilities, recommendation
ranking, explanation quality, or launch behavior.
