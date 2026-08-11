# Unsupported Intent Evaluation Set

`queries.json` contains a small bilingual set of unsupported or
out-of-domain queries. Expected intent is always `null` / `unknownIntent`.

This fixture is evaluation-only. It must not be used as runtime knowledge,
prompt examples, keyword-rule input, dynamic capability input, or embedding
training/tuning data.

Metrics derived from this set:

- OOD rejection accuracy.
- OOD false-positive rate.
- Ukrainian and English OOD results separately.
- Lexically misleading negative cases separately where useful.
