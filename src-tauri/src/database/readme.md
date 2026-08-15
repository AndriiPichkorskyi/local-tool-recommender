# Database

This directory contains the SQLite persistence layer. It stores the reference catalog, detected device state, documentation index, embeddings, capability evidence, and scan/enrichment state.

## Files

- `mod.rs`: database initialization and top-level helpers.
- `models.rs`: persisted record types shared by backend modules.
- `repository.rs`: SQLite queries and mutations.
- `schema.rs`: schema creation and migrations.
- `seed.rs`: seeded/reference catalog data and curated mappings.
