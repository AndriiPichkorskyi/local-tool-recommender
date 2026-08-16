// File overview: Creates and migrates the SQLite schema for the local recommender database.

use rusqlite::Connection;

const SCHEMA_VERSION: i64 = 12;

const SCHEMA_SQL: &str = r#"
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS capabilities (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    origin TEXT NOT NULL DEFAULT 'seeded' CHECK (origin IN ('seeded', 'discovered')),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS applications (
    id TEXT PRIMARY KEY,
    identifier TEXT,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    is_system INTEGER NOT NULL CHECK (is_system IN (0, 1)),
    is_free INTEGER NOT NULL CHECK (is_free IN (0, 1)),
    is_local INTEGER NOT NULL CHECK (is_local IN (0, 1))
);

CREATE TABLE IF NOT EXISTS application_capabilities (
    application_id TEXT NOT NULL,
    capability_id TEXT NOT NULL,
    confidence REAL NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0),
    PRIMARY KEY (application_id, capability_id),
    FOREIGN KEY (application_id) REFERENCES applications(id) ON DELETE CASCADE,
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS detected_applications (
    id TEXT PRIMARY KEY,
    application_id TEXT,
    identifier TEXT,
    match_method TEXT NOT NULL DEFAULT 'unmatched' CHECK (
        match_method IN ('identifier', 'normalizedName', 'ambiguous', 'unmatched')
    ),
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    version TEXT,
    platform TEXT NOT NULL,
    detected_at TEXT NOT NULL,
    FOREIGN KEY (application_id) REFERENCES applications(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS application_metadata (
    id TEXT PRIMARY KEY,
    detected_application_id TEXT NOT NULL,
    source_type TEXT NOT NULL,
    metadata_key TEXT NOT NULL,
    metadata_value TEXT NOT NULL,
    collected_at TEXT NOT NULL,
    UNIQUE (detected_application_id, source_type, metadata_key),
    FOREIGN KEY (detected_application_id) REFERENCES detected_applications(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_application_metadata_detected_application_id
    ON application_metadata(detected_application_id);

-- Migration 10: FTS5 index over application_metadata values (NS*UsageDescription,
-- LSApplicationCategoryType, and everything else collected in application_metadata).
-- This is a standalone FTS5 table, not an external-content one: application_metadata
-- has a TEXT PRIMARY KEY, so it has no INTEGER PRIMARY KEY alias, and SQLite may
-- renumber the implicit rowid of a table without one on VACUUM. An external-content
-- FTS5 index keyed by that implicit rowid would silently desync from its shadow
-- tables the next time the database is vacuumed. Rewriting application_metadata with
-- a surrogate INTEGER PRIMARY KEY was rejected: it is a wider, riskier schema change
-- for a table other code already keys and joins on by its TEXT id. Instead this table
-- carries its own small copy of metadata_value, keyed by the stable application_metadata_id,
-- and rows are kept in sync by triggers below rather than content_rowid. The
-- duplicated text is a handful of short strings per app, so the storage cost is
-- negligible.
CREATE VIRTUAL TABLE IF NOT EXISTS application_metadata_fts USING fts5(
    application_metadata_id UNINDEXED,
    metadata_value,
    tokenize = 'unicode61'
);

CREATE TRIGGER IF NOT EXISTS application_metadata_fts_after_insert
AFTER INSERT ON application_metadata
BEGIN
    INSERT INTO application_metadata_fts (application_metadata_id, metadata_value)
    VALUES (new.id, new.metadata_value);
END;

CREATE TRIGGER IF NOT EXISTS application_metadata_fts_after_update
AFTER UPDATE ON application_metadata
BEGIN
    DELETE FROM application_metadata_fts WHERE application_metadata_id = old.id;
    INSERT INTO application_metadata_fts (application_metadata_id, metadata_value)
    VALUES (new.id, new.metadata_value);
END;

CREATE TRIGGER IF NOT EXISTS application_metadata_fts_after_delete
AFTER DELETE ON application_metadata
BEGIN
    DELETE FROM application_metadata_fts WHERE application_metadata_id = old.id;
END;

CREATE TABLE IF NOT EXISTS documentation_sources (
    id TEXT PRIMARY KEY,
    detected_application_id TEXT NOT NULL,
    source_type TEXT NOT NULL,
    source_reference TEXT NOT NULL,
    title TEXT,
    collected_at TEXT NOT NULL,
    UNIQUE (detected_application_id, source_type, source_reference),
    FOREIGN KEY (detected_application_id) REFERENCES detected_applications(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_documentation_sources_detected_application_id
    ON documentation_sources(detected_application_id);

CREATE TABLE IF NOT EXISTS document_chunks (
    id TEXT PRIMARY KEY,
    documentation_source_id TEXT NOT NULL,
    detected_application_id TEXT NOT NULL,
    chunk_index INTEGER NOT NULL,
    text TEXT NOT NULL,
    text_hash TEXT NOT NULL,
    parser_version TEXT NOT NULL,
    chunker_version TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (documentation_source_id, parser_version, chunker_version, chunk_index),
    FOREIGN KEY (documentation_source_id) REFERENCES documentation_sources(id) ON DELETE CASCADE,
    FOREIGN KEY (detected_application_id) REFERENCES detected_applications(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_document_chunks_documentation_source_id
    ON document_chunks(documentation_source_id);

CREATE INDEX IF NOT EXISTS idx_document_chunks_detected_application_id
    ON document_chunks(detected_application_id);

-- Migration 10: FTS5 lexical index over document_chunks(text). document_chunks.id
-- is TEXT, so it has no INTEGER PRIMARY KEY rowid alias -- like application_metadata
-- above, an implicit-rowid-keyed external-content FTS5 table would silently desync
-- from document_chunks the next time the database is vacuumed, since only a
-- declared `INTEGER PRIMARY KEY` column is exempt from VACUUM renumbering.
-- Rebuilding document_chunks around a surrogate INTEGER PRIMARY KEY was rejected:
-- document_chunk_embeddings and capability discovery both reference
-- document_chunks.id as a stable TEXT foreign key today, and swapping the table's
-- primary key out from under them for this migration would be a much larger,
-- riskier change than the FTS index itself. So this is a standalone FTS5 table,
-- not external-content: it carries its own copy of the chunk text, keyed by the
-- existing stable document_chunk_id, and is kept in sync by triggers rather than
-- content_rowid. Chunk text is capped at a few thousand characters and the corpus
-- is a few thousand chunks, so duplicating it into the index is a few MB, not a
-- concern.
CREATE VIRTUAL TABLE IF NOT EXISTS document_chunks_fts USING fts5(
    document_chunk_id UNINDEXED,
    text,
    tokenize = 'unicode61'
);

CREATE TRIGGER IF NOT EXISTS document_chunks_fts_after_insert
AFTER INSERT ON document_chunks
BEGIN
    INSERT INTO document_chunks_fts (document_chunk_id, text) VALUES (new.id, new.text);
END;

CREATE TRIGGER IF NOT EXISTS document_chunks_fts_after_update
AFTER UPDATE ON document_chunks
BEGIN
    DELETE FROM document_chunks_fts WHERE document_chunk_id = old.id;
    INSERT INTO document_chunks_fts (document_chunk_id, text) VALUES (new.id, new.text);
END;

CREATE TRIGGER IF NOT EXISTS document_chunks_fts_after_delete
AFTER DELETE ON document_chunks
BEGIN
    DELETE FROM document_chunks_fts WHERE document_chunk_id = old.id;
END;

CREATE TABLE IF NOT EXISTS document_chunk_embeddings (
    document_chunk_id TEXT NOT NULL,
    embedding_model TEXT NOT NULL,
    model_version TEXT NOT NULL,
    embedding TEXT NOT NULL,
    source_text_hash TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (document_chunk_id, embedding_model, model_version),
    FOREIGN KEY (document_chunk_id) REFERENCES document_chunks(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_document_chunk_embeddings_model
    ON document_chunk_embeddings(embedding_model, model_version);

CREATE TABLE IF NOT EXISTS capability_evidence (
    id TEXT PRIMARY KEY,
    detected_application_id TEXT NOT NULL,
    capability_id TEXT NOT NULL,
    source_type TEXT NOT NULL,
    source_reference TEXT NOT NULL,
    evidence_text TEXT NOT NULL,
    confidence REAL NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0),
    inference_method TEXT NOT NULL,
    collected_at TEXT NOT NULL,
    UNIQUE (
        detected_application_id,
        capability_id,
        source_type,
        source_reference,
        inference_method
    ),
    FOREIGN KEY (detected_application_id) REFERENCES detected_applications(id) ON DELETE CASCADE,
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_capability_evidence_detected_application_id
    ON capability_evidence(detected_application_id);

CREATE INDEX IF NOT EXISTS idx_capability_evidence_capability_id
    ON capability_evidence(capability_id);

CREATE TABLE IF NOT EXISTS capability_embeddings (
    capability_id TEXT NOT NULL,
    embedding_model TEXT NOT NULL,
    model_version TEXT NOT NULL,
    embedding TEXT NOT NULL,
    source_text_hash TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (capability_id, embedding_model, model_version),
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_capability_embeddings_model
    ON capability_embeddings(embedding_model, model_version);

CREATE TABLE IF NOT EXISTS documentation_analysis_state (
    documentation_source_id TEXT PRIMARY KEY,
    detected_application_id TEXT NOT NULL,
    source_content_hash TEXT NOT NULL,
    extraction_model TEXT NOT NULL,
    embedding_model TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('succeeded', 'failed', 'skipped')),
    error TEXT,
    analyzed_at TEXT NOT NULL,
    proposal_count INTEGER NOT NULL,
    evidence_count INTEGER NOT NULL,
    FOREIGN KEY (documentation_source_id) REFERENCES documentation_sources(id) ON DELETE CASCADE,
    FOREIGN KEY (detected_application_id) REFERENCES detected_applications(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_documentation_analysis_detected_application_id
    ON documentation_analysis_state(detected_application_id);

CREATE TABLE IF NOT EXISTS capability_examples (
    id TEXT PRIMARY KEY,
    capability_id TEXT NOT NULL,
    text TEXT NOT NULL,
    language TEXT NOT NULL,
    UNIQUE (capability_id, text, language),
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS application_instructions (
    id TEXT PRIMARY KEY,
    application_id TEXT NOT NULL,
    capability_id TEXT NOT NULL,
    language TEXT NOT NULL,
    content TEXT NOT NULL,
    UNIQUE (application_id, capability_id, language),
    FOREIGN KEY (application_id) REFERENCES applications(id) ON DELETE CASCADE,
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS scan_state (
    platform TEXT PRIMARY KEY,
    last_successful_scan_at TEXT NOT NULL,
    scanner_version INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS application_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

INSERT OR IGNORE INTO schema_migrations (version) VALUES (1);
INSERT OR IGNORE INTO schema_migrations (version) VALUES (2);
INSERT OR IGNORE INTO schema_migrations (version) VALUES (3);
INSERT OR IGNORE INTO schema_migrations (version) VALUES (4);
"#;

// Migration 11: OS-derived Automator action catalog (see
// docs/os-derived-capability-catalog.md §5). `capability_io` carries the
// AMAccepts/AMProvides typed edges; `capability_localizations` carries one
// row per capability per additional locale beyond the canonical English
// `capabilities.name`/`description` (only English + the locale the OS
// currently reports for the user are collected -- see AGENTS.md §26.1).
const CAPABILITY_IO_AND_LOCALIZATION_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS capability_io (
    capability_id TEXT NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('accepts', 'provides')),
    uti_type TEXT NOT NULL,
    PRIMARY KEY (capability_id, direction, uti_type),
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_capability_io_capability_id
    ON capability_io(capability_id);

CREATE TABLE IF NOT EXISTS capability_localizations (
    capability_id TEXT NOT NULL,
    locale TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    PRIMARY KEY (capability_id, locale),
    FOREIGN KEY (capability_id) REFERENCES capabilities(id) ON DELETE CASCADE
);
"#;

/// Widens `capabilities.origin` to accept `'automator'` and adds the
/// `source_application`/`category` columns (`AMApplication`/`AMCategory`).
/// SQLite has no `ALTER TABLE ... ALTER COLUMN`, so a `CHECK` constraint can
/// only be changed by recreating the table. This follows SQLite's documented
/// 12-step procedure (`https://www.sqlite.org/lang_altertable.html`,
/// "Making Other Kinds Of Table Schema Changes"): build the replacement
/// under a temporary name, copy the data in, drop the original, then rename
/// the replacement into place -- in that order. Renaming the *original*
/// table out of the way first (the more obvious-looking approach) is wrong:
/// `application_capabilities`, `capability_evidence`, and every other table
/// with `FOREIGN KEY (...) REFERENCES capabilities(id)` would have that
/// reference silently rewritten to follow the rename, then left dangling
/// once the renamed table is dropped. Renaming the replacement table into
/// the original name instead leaves those references untouched, since they
/// already say `capabilities`. Guarded by the migrations table so the
/// rebuild runs at most once.
fn widen_capabilities_for_automator_origin(connection: &Connection) -> rusqlite::Result<()> {
    let already_applied: i64 = connection.query_row(
        "SELECT COUNT(*) FROM schema_migrations WHERE version = 11",
        [],
        |row| row.get(0),
    )?;

    if already_applied > 0 {
        return Ok(());
    }

    connection.execute_batch(
        r#"
        PRAGMA foreign_keys = OFF;

        BEGIN IMMEDIATE TRANSACTION;

        CREATE TABLE capabilities_with_automator_origin (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL,
            origin TEXT NOT NULL DEFAULT 'seeded' CHECK (
                origin IN ('seeded', 'discovered', 'automator')
            ),
            source_application TEXT,
            category TEXT,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );

        INSERT INTO capabilities_with_automator_origin (
            id, name, description, origin, created_at, updated_at
        )
        SELECT id, name, description, origin, created_at, updated_at
        FROM capabilities;

        DROP TABLE capabilities;

        ALTER TABLE capabilities_with_automator_origin RENAME TO capabilities;

        COMMIT;

        PRAGMA foreign_keys = ON;
        "#,
    )
}

/// Migration 12: FTS5 lexical index over the capability catalog (see
/// `docs/os-derived-capability-catalog.md` §5.3). Searchable capability text
/// is split across three source tables -- canonical `capabilities.name`/
/// `.description`, per-locale `capability_localizations`, and per-language
/// `capability_examples` keywords (Automator's `AMKeywords`) -- so unlike
/// `document_chunks_fts`/`application_metadata_fts` above (one FTS row per
/// source row, keyed by that row's own stable id) this table carries a
/// synthetic `fts_row_id` that disambiguates which source table and which
/// specific row produced each FTS row: `capability_localizations` has no
/// standalone single-column primary key, and a capability legitimately has
/// many rows across all three sources sharing one `capability_id`, so
/// `capability_id` alone cannot be used as the row-delete key the way
/// `document_chunk_id` is on `document_chunks_fts`. Standalone (not
/// external-content) FTS5, for the same VACUUM-and-TEXT-primary-key reason
/// documented on `document_chunks_fts` above.
const CAPABILITIES_FTS_SQL: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS capabilities_fts USING fts5(
    fts_row_id UNINDEXED,
    capability_id UNINDEXED,
    text,
    tokenize = 'unicode61'
);

CREATE TRIGGER IF NOT EXISTS capabilities_fts_after_insert
AFTER INSERT ON capabilities
BEGIN
    INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
    VALUES ('capability:' || new.id, new.id, new.name || ' ' || new.description);
END;

CREATE TRIGGER IF NOT EXISTS capabilities_fts_after_update
AFTER UPDATE ON capabilities
BEGIN
    DELETE FROM capabilities_fts WHERE fts_row_id = 'capability:' || old.id;
    INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
    VALUES ('capability:' || new.id, new.id, new.name || ' ' || new.description);
END;

CREATE TRIGGER IF NOT EXISTS capabilities_fts_after_delete
AFTER DELETE ON capabilities
BEGIN
    DELETE FROM capabilities_fts WHERE fts_row_id = 'capability:' || old.id;
END;

CREATE TRIGGER IF NOT EXISTS capability_localizations_fts_after_insert
AFTER INSERT ON capability_localizations
BEGIN
    INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
    VALUES (
        'localization:' || new.capability_id || ':' || new.locale,
        new.capability_id,
        new.name || ' ' || new.description
    );
END;

CREATE TRIGGER IF NOT EXISTS capability_localizations_fts_after_update
AFTER UPDATE ON capability_localizations
BEGIN
    DELETE FROM capabilities_fts
        WHERE fts_row_id = 'localization:' || old.capability_id || ':' || old.locale;
    INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
    VALUES (
        'localization:' || new.capability_id || ':' || new.locale,
        new.capability_id,
        new.name || ' ' || new.description
    );
END;

CREATE TRIGGER IF NOT EXISTS capability_localizations_fts_after_delete
AFTER DELETE ON capability_localizations
BEGIN
    DELETE FROM capabilities_fts
        WHERE fts_row_id = 'localization:' || old.capability_id || ':' || old.locale;
END;

CREATE TRIGGER IF NOT EXISTS capability_examples_fts_after_insert
AFTER INSERT ON capability_examples
BEGIN
    INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
    VALUES ('example:' || new.id, new.capability_id, new.text);
END;

CREATE TRIGGER IF NOT EXISTS capability_examples_fts_after_update
AFTER UPDATE ON capability_examples
BEGIN
    DELETE FROM capabilities_fts WHERE fts_row_id = 'example:' || old.id;
    INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
    VALUES ('example:' || new.id, new.capability_id, new.text);
END;

CREATE TRIGGER IF NOT EXISTS capability_examples_fts_after_delete
AFTER DELETE ON capability_examples
BEGIN
    DELETE FROM capabilities_fts WHERE fts_row_id = 'example:' || old.id;
END;
"#;

/// One-time backfill of rows written before migration 12 existed, idempotent
/// for the same reason as `backfill_document_chunks_fts`/
/// `backfill_application_metadata_fts`: only inserts an `fts_row_id` not
/// already present, so re-running migrations never duplicates rows.
fn backfill_capabilities_fts(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute(
        r#"
        INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
        SELECT 'capability:' || id, id, name || ' ' || description
        FROM capabilities
        WHERE ('capability:' || id) NOT IN (SELECT fts_row_id FROM capabilities_fts)
        "#,
        [],
    )?;
    connection.execute(
        r#"
        INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
        SELECT 'localization:' || capability_id || ':' || locale, capability_id, name || ' ' || description
        FROM capability_localizations
        WHERE ('localization:' || capability_id || ':' || locale) NOT IN (
            SELECT fts_row_id FROM capabilities_fts
        )
        "#,
        [],
    )?;
    connection.execute(
        r#"
        INSERT INTO capabilities_fts (fts_row_id, capability_id, text)
        SELECT 'example:' || id, capability_id, text
        FROM capability_examples
        WHERE ('example:' || id) NOT IN (SELECT fts_row_id FROM capabilities_fts)
        "#,
        [],
    )?;

    Ok(())
}

pub fn run_migrations(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA_SQL)?;
    add_column_if_missing(connection, "applications", "identifier", "identifier TEXT")?;
    add_column_if_missing(
        connection,
        "detected_applications",
        "identifier",
        "identifier TEXT",
    )?;
    add_column_if_missing(
        connection,
        "detected_applications",
        "match_method",
        r#"match_method TEXT NOT NULL DEFAULT 'unmatched' CHECK (
            match_method IN ('identifier', 'normalizedName', 'ambiguous', 'unmatched')
        )"#,
    )?;
    add_column_if_missing(
        connection,
        "capabilities",
        "origin",
        "origin TEXT NOT NULL DEFAULT 'seeded' CHECK (origin IN ('seeded', 'discovered'))",
    )?;
    add_column_if_missing(connection, "capabilities", "created_at", "created_at TEXT")?;
    add_column_if_missing(connection, "capabilities", "updated_at", "updated_at TEXT")?;
    connection.execute(
        "UPDATE capabilities SET created_at = COALESCE(created_at, CURRENT_TIMESTAMP)",
        [],
    )?;
    connection.execute(
        "UPDATE capabilities SET updated_at = COALESCE(updated_at, CURRENT_TIMESTAMP)",
        [],
    )?;
    connection.execute(
        r#"
        CREATE UNIQUE INDEX IF NOT EXISTS idx_applications_platform_identifier
            ON applications(platform, identifier)
            WHERE identifier IS NOT NULL
        "#,
        [],
    )?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (5)",
        [],
    )?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (6)",
        [],
    )?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (7)",
        [],
    )?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (8)",
        [],
    )?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (9)",
        [],
    )?;
    backfill_document_chunks_fts(connection)?;
    backfill_application_metadata_fts(connection)?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (10)",
        [],
    )?;
    widen_capabilities_for_automator_origin(connection)?;
    connection.execute_batch(CAPABILITY_IO_AND_LOCALIZATION_SQL)?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (11)",
        [],
    )?;
    connection.execute_batch(CAPABILITIES_FTS_SQL)?;
    backfill_capabilities_fts(connection)?;
    connection.execute(
        "INSERT OR IGNORE INTO schema_migrations (version) VALUES (12)",
        [],
    )?;

    let version: i64 = connection.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;

    debug_assert_eq!(version, SCHEMA_VERSION);

    Ok(())
}

/// One-time backfill of rows written before migration 10 existed. Idempotent:
/// re-running only inserts chunks not already present in the FTS index, so
/// running migrations twice does not duplicate rows.
fn backfill_document_chunks_fts(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute(
        r#"
        INSERT INTO document_chunks_fts (document_chunk_id, text)
        SELECT id, text
        FROM document_chunks
        WHERE id NOT IN (SELECT document_chunk_id FROM document_chunks_fts)
        "#,
        [],
    )?;

    Ok(())
}

/// One-time backfill of rows written before migration 10 existed. Idempotent
/// for the same reason as `backfill_document_chunks_fts`.
fn backfill_application_metadata_fts(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute(
        r#"
        INSERT INTO application_metadata_fts (application_metadata_id, metadata_value)
        SELECT id, metadata_value
        FROM application_metadata
        WHERE id NOT IN (SELECT application_metadata_id FROM application_metadata_fts)
        "#,
        [],
    )?;

    Ok(())
}

fn add_column_if_missing(
    connection: &Connection,
    table_name: &str,
    column_name: &str,
    column_definition: &str,
) -> rusqlite::Result<()> {
    let column_exists = match table_name {
        "applications" => table_has_column(connection, table_name, column_name)?,
        "detected_applications" => table_has_column(connection, table_name, column_name)?,
        "capabilities" => table_has_column(connection, table_name, column_name)?,
        _ => unreachable!("unsupported migration table requested"),
    };

    if !column_exists {
        let sql = format!("ALTER TABLE {table_name} ADD COLUMN {column_definition}");
        connection.execute(&sql, [])?;
    }

    Ok(())
}

fn table_has_column(
    connection: &Connection,
    table_name: &str,
    column_name: &str,
) -> rusqlite::Result<bool> {
    let sql = format!("PRAGMA table_info({table_name})");
    let mut statement = connection.prepare(&sql)?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(columns.iter().any(|column| column == column_name))
}
