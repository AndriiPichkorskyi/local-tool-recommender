# Recommendation Scenario Fixtures

`scenarios.json` contains small frozen device-state fixtures for recommendation
evaluation. These scenarios evaluate the deterministic candidate resolver,
ranking engine, and explanation generator after intent has already resolved to
a canonical capability ID.

They are evaluation-only and must not be used as runtime detected application
data or as a capability catalog seed.

Each scenario freezes:

- platform;
- selected capability;
- catalog application facts needed by ranking;
- detected applications;
- persisted capability evidence;
- acceptable expected applications;
- optional expected primary applications.
