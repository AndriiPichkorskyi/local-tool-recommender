// File overview: Creates and migrates the SQLite schema for the local recommender database.

use rusqlite::Connection;

const SCHEMA_VERSION: i64 = 9;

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

    let version: i64 = connection.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;

    debug_assert_eq!(version, SCHEMA_VERSION);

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
