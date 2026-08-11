# Ambiguous Intent Evaluation Set

`queries.json` contains a small bilingual set of intentionally ambiguous
queries. These cases are not scored with exact single-label accuracy.

Each record has:

- `acceptableCapabilityIds`: capability IDs that are reasonable interpretations.
- `allowUnknown`: whether abstention is acceptable.

This fixture is evaluation-only. It must not be used as runtime knowledge,
prompt examples, keyword-rule input, dynamic capability input, or embedding
tuning data.
