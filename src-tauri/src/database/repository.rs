// File overview: Implements SQLite read/write operations for catalog, device knowledge, evidence, and embeddings.

use std::path::Path;

use rusqlite::{params, params_from_iter, types::Type, Connection, OptionalExtension};

#[cfg(test)]
use super::models::CapabilityIoDirection;
#[cfg(test)]
use super::models::TestRecommendationRecord;
use super::models::{
    ApplicationCapabilityRecord, ApplicationInstructionRecord, ApplicationMetadataFtsMatchRecord,
    ApplicationMetadataRecord, ApplicationRecord, AutomatorCapabilityRecord,
    CandidateEvidenceJoinRecord, CapabilityDetailRecord, CapabilityEmbeddingRecord,
    CapabilityEvidenceRecord, CapabilityExampleRecord, CapabilityFtsMatchRecord,
    CapabilityIoRecord, CapabilityLocalizationRecord, CapabilityRecord, DetectedApplicationRecord,
    DocumentChunkEmbeddingJoinRecord, DocumentChunkEmbeddingRecord, DocumentChunkFtsMatchRecord,
    DocumentChunkRecord, DocumentationAnalysisRecord, DocumentationSourceRecord,
    PersistedDetectedApplicationRecord, ScanStateRecord,
};
use super::schema;
use super::DatabaseResult;

/// FTS5 `snippet()` token budget for lexical hit snippets (see
/// `search_document_chunks_fts`/`search_application_metadata_fts`): enough
/// tokens to show the sentence(s) around the actual match, not the whole
/// column. SQLite caps this function's token-count argument at 64.
const FTS_SNIPPET_MAX_TOKENS: i64 = 32;
const FTS_SNIPPET_ELLIPSIS: &str = "\u{2026}";

pub struct Repository {
    connection: Connection,
}

impl Repository {
    pub fn open(database_path: &Path) -> DatabaseResult<Self> {
        let connection = Connection::open(database_path)?;
        schema::run_migrations(&connection)?;

        Ok(Self { connection })
    }

    #[cfg(any(test, debug_assertions))]
    pub(crate) fn open_in_memory() -> DatabaseResult<Self> {
        let connection = Connection::open_in_memory()?;
        schema::run_migrations(&connection)?;

        Ok(Self { connection })
    }

    #[cfg(test)]
    pub(crate) fn open_existing_read_only(database_path: &Path) -> DatabaseResult<Self> {
        let connection =
            Connection::open_with_flags(database_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;

        Ok(Self { connection })
    }

    pub fn upsert_capability(&self, capability: &CapabilityRecord) -> rusqlite::Result<()> {
        self.upsert_capability_with_origin(capability, "seeded")
    }

    pub fn upsert_capability_with_origin(
        &self,
        capability: &CapabilityRecord,
        origin: &str,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capabilities (id, name, description, origin, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                updated_at = CURRENT_TIMESTAMP
            "#,
            params![
                capability.id,
                capability.name,
                capability.description,
                origin
            ],
        )?;

        Ok(())
    }

    pub fn upsert_automator_capability(
        &self,
        capability: &AutomatorCapabilityRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capabilities (
                id, name, description, origin, source_application, category,
                created_at, updated_at
            )
            VALUES (?1, ?2, ?3, 'automator', ?4, ?5, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                source_application = excluded.source_application,
                category = excluded.category,
                updated_at = CURRENT_TIMESTAMP
            "#,
            params![
                capability.id,
                capability.name,
                capability.description,
                capability.source_application,
                capability.category,
            ],
        )?;

        Ok(())
    }

    pub fn delete_capabilities_by_origin(&self, origin: &str) -> rusqlite::Result<usize> {
        self.connection.execute(
            "DELETE FROM capabilities WHERE origin = ?1",
            params![origin],
        )
    }

    pub fn upsert_capability_io(&self, io: &CapabilityIoRecord) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capability_io (capability_id, direction, uti_type)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(capability_id, direction, uti_type) DO NOTHING
            "#,
            params![io.capability_id, io.direction.as_str(), io.uti_type],
        )?;

        Ok(())
    }

    #[cfg(test)]
    pub fn list_capability_io(
        &self,
        capability_id: &str,
    ) -> rusqlite::Result<Vec<CapabilityIoRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT capability_id, direction, uti_type
            FROM capability_io
            WHERE capability_id = ?1
            ORDER BY direction, uti_type
            "#,
        )?;

        let records = statement
            .query_map(params![capability_id], |row| {
                let direction: String = row.get(1)?;

                Ok(CapabilityIoRecord {
                    capability_id: row.get(0)?,
                    direction: capability_io_direction_from_str(&direction),
                    uti_type: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_capability_localization(
        &self,
        localization: &CapabilityLocalizationRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capability_localizations (capability_id, locale, name, description)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(capability_id, locale) DO UPDATE SET
                name = excluded.name,
                description = excluded.description
            "#,
            params![
                localization.capability_id,
                localization.locale,
                localization.name,
                localization.description
            ],
        )?;

        Ok(())
    }

    #[cfg(test)]
    pub fn list_capability_localizations(
        &self,
        capability_id: &str,
    ) -> rusqlite::Result<Vec<CapabilityLocalizationRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT capability_id, locale, name, description
            FROM capability_localizations
            WHERE capability_id = ?1
            ORDER BY locale
            "#,
        )?;

        let records = statement
            .query_map(params![capability_id], |row| {
                Ok(CapabilityLocalizationRecord {
                    capability_id: row.get(0)?,
                    locale: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn list_capabilities(&self) -> rusqlite::Result<Vec<CapabilityRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT id, name, description
            FROM capabilities
            ORDER BY id
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(CapabilityRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn list_capability_details(&self) -> rusqlite::Result<Vec<CapabilityDetailRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT id, name, description, origin, created_at, updated_at
            FROM capabilities
            ORDER BY id
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(CapabilityDetailRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    origin: row.get(3)?,
                    created_at: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    #[cfg(test)]
    pub fn get_capability(
        &self,
        capability_id: &str,
    ) -> rusqlite::Result<Option<CapabilityRecord>> {
        self.connection
            .query_row(
                r#"
                SELECT id, name, description
                FROM capabilities
                WHERE id = ?1
                "#,
                params![capability_id],
                |row| {
                    Ok(CapabilityRecord {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                    })
                },
            )
            .optional()
    }

    pub fn capability_exists(&self, capability_id: &str) -> rusqlite::Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM capabilities WHERE id = ?1)",
            params![capability_id],
            |row| row.get(0),
        )
    }

    pub fn capability_has_evidence(&self, capability_id: &str) -> rusqlite::Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM capability_evidence WHERE capability_id = ?1)",
            params![capability_id],
            |row| row.get(0),
        )
    }

    pub fn upsert_application(&self, application: &ApplicationRecord) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO applications (id, identifier, name, platform, is_system, is_free, is_local)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(id) DO UPDATE SET
                identifier = excluded.identifier,
                name = excluded.name,
                platform = excluded.platform,
                is_system = excluded.is_system,
                is_free = excluded.is_free,
                is_local = excluded.is_local
            "#,
            params![
                application.id,
                application.identifier,
                application.name,
                application.platform,
                bool_to_i64(application.is_system),
                bool_to_i64(application.is_free),
                bool_to_i64(application.is_local)
            ],
        )?;

        Ok(())
    }

    pub fn list_applications(&self) -> rusqlite::Result<Vec<ApplicationRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT id, identifier, name, platform, is_system, is_free, is_local
            FROM applications
            ORDER BY id
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(ApplicationRecord {
                    id: row.get(0)?,
                    identifier: row.get(1)?,
                    name: row.get(2)?,
                    platform: row.get(3)?,
                    is_system: i64_to_bool(row.get(4)?),
                    is_free: i64_to_bool(row.get(5)?),
                    is_local: i64_to_bool(row.get(6)?),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_detected_application(
        &self,
        application: &DetectedApplicationRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO detected_applications (
                id,
                application_id,
                identifier,
                match_method,
                name,
                path,
                version,
                platform,
                detected_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(id) DO UPDATE SET
                application_id = excluded.application_id,
                identifier = excluded.identifier,
                match_method = excluded.match_method,
                name = excluded.name,
                path = excluded.path,
                version = excluded.version,
                platform = excluded.platform,
                detected_at = excluded.detected_at
            "#,
            params![
                application.id,
                application.application_id,
                application.identifier,
                application.match_method,
                application.name,
                application.path,
                application.version,
                application.platform,
                application.detected_at
            ],
        )?;

        Ok(())
    }

    pub fn list_persisted_detected_applications(
        &self,
    ) -> rusqlite::Result<Vec<PersistedDetectedApplicationRecord>> {
        self.list_persisted_detected_applications_with_platform(None)
    }

    pub fn list_persisted_detected_applications_for_platform(
        &self,
        platform: &str,
    ) -> rusqlite::Result<Vec<PersistedDetectedApplicationRecord>> {
        self.list_persisted_detected_applications_with_platform(Some(platform))
    }

    fn list_persisted_detected_applications_with_platform(
        &self,
        platform: Option<&str>,
    ) -> rusqlite::Result<Vec<PersistedDetectedApplicationRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                da.id,
                da.application_id,
                da.identifier,
                da.match_method,
                da.name,
                da.path,
                da.version,
                da.platform,
                da.detected_at,
                a.id,
                a.identifier,
                a.name,
                a.platform,
                a.is_system,
                a.is_free,
                a.is_local
            FROM detected_applications da
            LEFT JOIN applications a ON a.id = da.application_id
            WHERE (?1 IS NULL OR da.platform = ?1)
            ORDER BY da.name COLLATE NOCASE, da.path
            "#,
        )?;

        let records = statement
            .query_map(params![platform], |row| {
                let catalog_application_id = row.get::<_, Option<String>>(9)?;

                let catalog_application = if let Some(id) = catalog_application_id {
                    Some(ApplicationRecord {
                        id,
                        identifier: row.get(10)?,
                        name: row.get(11)?,
                        platform: row.get(12)?,
                        is_system: i64_to_bool(row.get(13)?),
                        is_free: i64_to_bool(row.get(14)?),
                        is_local: i64_to_bool(row.get(15)?),
                    })
                } else {
                    None
                };

                Ok(PersistedDetectedApplicationRecord {
                    detected_application: DetectedApplicationRecord {
                        id: row.get(0)?,
                        application_id: row.get(1)?,
                        identifier: row.get(2)?,
                        match_method: row.get(3)?,
                        name: row.get(4)?,
                        path: row.get(5)?,
                        version: row.get(6)?,
                        platform: row.get(7)?,
                        detected_at: row.get(8)?,
                    },
                    catalog_application,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    #[cfg(test)]
    pub fn delete_detected_applications_except(
        &self,
        platform: &str,
        retained_detected_application_ids: &[String],
    ) -> rusqlite::Result<usize> {
        if retained_detected_application_ids.is_empty() {
            return self.connection.execute(
                "DELETE FROM detected_applications WHERE platform = ?1",
                params![platform],
            );
        }

        let placeholders = std::iter::repeat_n("?", retained_detected_application_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "DELETE FROM detected_applications WHERE platform = ? AND id NOT IN ({placeholders})"
        );
        let mut values = Vec::with_capacity(retained_detected_application_ids.len() + 1);
        values.push(platform.to_string());
        values.extend(retained_detected_application_ids.iter().cloned());

        self.connection
            .execute(&sql, params_from_iter(values.iter()))
    }

    pub fn delete_detected_applications_for_platform_by_ids(
        &self,
        platform: &str,
        detected_application_ids: &[String],
    ) -> rusqlite::Result<usize> {
        if detected_application_ids.is_empty() {
            return Ok(0);
        }

        let placeholders = std::iter::repeat_n("?", detected_application_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "DELETE FROM detected_applications WHERE platform = ? AND id IN ({placeholders})"
        );
        let mut values = Vec::with_capacity(detected_application_ids.len() + 1);
        values.push(platform.to_string());
        values.extend(detected_application_ids.iter().cloned());

        self.connection
            .execute(&sql, params_from_iter(values.iter()))
    }

    #[cfg(test)]
    pub fn delete_collected_application_data_for_platform(
        &self,
        platform: &str,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            DELETE FROM capability_evidence
            WHERE detected_application_id IN (
                SELECT id FROM detected_applications WHERE platform = ?1
            )
                AND inference_method <> 'local_ai_documentation'
            "#,
            params![platform],
        )?;
        self.connection.execute(
            r#"
            DELETE FROM documentation_sources
            WHERE detected_application_id IN (
                SELECT id FROM detected_applications WHERE platform = ?1
            )
            "#,
            params![platform],
        )?;
        self.connection.execute(
            r#"
            DELETE FROM application_metadata
            WHERE detected_application_id IN (
                SELECT id FROM detected_applications WHERE platform = ?1
            )
            "#,
            params![platform],
        )?;

        Ok(())
    }

    pub fn delete_collected_application_data_for_detected_applications(
        &self,
        detected_application_ids: &[String],
    ) -> rusqlite::Result<()> {
        if detected_application_ids.is_empty() {
            return Ok(());
        }

        let placeholders = std::iter::repeat_n("?", detected_application_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            r#"
            DELETE FROM capability_evidence
            WHERE detected_application_id IN ({placeholders})
            "#
        );
        self.connection
            .execute(&sql, params_from_iter(detected_application_ids.iter()))?;

        let sql = format!(
            r#"
            DELETE FROM documentation_sources
            WHERE detected_application_id IN ({placeholders})
            "#
        );
        self.connection
            .execute(&sql, params_from_iter(detected_application_ids.iter()))?;

        let sql = format!(
            r#"
            DELETE FROM application_metadata
            WHERE detected_application_id IN ({placeholders})
            "#
        );
        self.connection
            .execute(&sql, params_from_iter(detected_application_ids.iter()))?;

        Ok(())
    }

    pub fn begin_immediate_transaction(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("BEGIN IMMEDIATE TRANSACTION")
    }

    pub fn commit_transaction(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("COMMIT")
    }

    pub fn rollback_transaction(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("ROLLBACK")
    }

    pub fn current_timestamp(&self) -> rusqlite::Result<String> {
        self.connection
            .query_row("SELECT CURRENT_TIMESTAMP", [], |row| row.get(0))
    }

    pub fn upsert_scan_state(&self, scan_state: &ScanStateRecord) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO scan_state (platform, last_successful_scan_at, scanner_version)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(platform) DO UPDATE SET
                last_successful_scan_at = excluded.last_successful_scan_at,
                scanner_version = excluded.scanner_version
            "#,
            params![
                scan_state.platform,
                scan_state.last_successful_scan_at,
                scan_state.scanner_version
            ],
        )?;

        Ok(())
    }

    pub fn get_scan_state(&self, platform: &str) -> rusqlite::Result<Option<ScanStateRecord>> {
        self.connection
            .query_row(
                r#"
                SELECT platform, last_successful_scan_at, scanner_version
                FROM scan_state
                WHERE platform = ?1
                "#,
                params![platform],
                |row| {
                    Ok(ScanStateRecord {
                        platform: row.get(0)?,
                        last_successful_scan_at: row.get(1)?,
                        scanner_version: row.get(2)?,
                    })
                },
            )
            .optional()
    }

    pub fn get_application_setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row(
                r#"
                SELECT value
                FROM application_settings
                WHERE key = ?1
                "#,
                params![key],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn upsert_application_setting(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO application_settings (key, value, updated_at)
            VALUES (?1, ?2, CURRENT_TIMESTAMP)
            ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at
            "#,
            params![key, value],
        )?;

        Ok(())
    }

    pub fn upsert_application_capability(
        &self,
        mapping: &ApplicationCapabilityRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO application_capabilities (application_id, capability_id, confidence)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(application_id, capability_id) DO UPDATE SET
                confidence = excluded.confidence
            "#,
            params![
                mapping.application_id,
                mapping.capability_id,
                mapping.confidence
            ],
        )?;

        Ok(())
    }

    pub fn list_application_capabilities_for_application(
        &self,
        application_id: &str,
    ) -> rusqlite::Result<Vec<ApplicationCapabilityRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT application_id, capability_id, confidence
            FROM application_capabilities
            WHERE application_id = ?1
            ORDER BY capability_id
            "#,
        )?;

        let records = statement
            .query_map(params![application_id], |row| {
                Ok(ApplicationCapabilityRecord {
                    application_id: row.get(0)?,
                    capability_id: row.get(1)?,
                    confidence: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_capability_example(
        &self,
        example: &CapabilityExampleRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capability_examples (id, capability_id, text, language)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(id) DO UPDATE SET
                capability_id = excluded.capability_id,
                text = excluded.text,
                language = excluded.language
            "#,
            params![
                example.id,
                example.capability_id,
                example.text,
                example.language
            ],
        )?;

        Ok(())
    }

    /// Every `capability_localizations` row, ordered by capability then
    /// locale. Used by `capability_discovery::embeddings::ensure_capability_embeddings`
    /// to fold localized text into what gets embedded without one query per
    /// capability.
    pub fn list_all_capability_localizations(
        &self,
    ) -> rusqlite::Result<Vec<CapabilityLocalizationRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT capability_id, locale, name, description
            FROM capability_localizations
            ORDER BY capability_id, locale
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(CapabilityLocalizationRecord {
                    capability_id: row.get(0)?,
                    locale: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn list_capability_examples(&self) -> rusqlite::Result<Vec<CapabilityExampleRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT id, capability_id, text, language
            FROM capability_examples
            ORDER BY capability_id, language, id
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(CapabilityExampleRecord {
                    id: row.get(0)?,
                    capability_id: row.get(1)?,
                    text: row.get(2)?,
                    language: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_application_instruction(
        &self,
        instruction: &ApplicationInstructionRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO application_instructions (
                id,
                application_id,
                capability_id,
                language,
                content
            )
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(id) DO UPDATE SET
                application_id = excluded.application_id,
                capability_id = excluded.capability_id,
                language = excluded.language,
                content = excluded.content
            "#,
            params![
                instruction.id,
                instruction.application_id,
                instruction.capability_id,
                instruction.language,
                instruction.content
            ],
        )?;

        Ok(())
    }

    pub fn upsert_application_metadata(
        &self,
        metadata: &ApplicationMetadataRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO application_metadata (
                id,
                detected_application_id,
                source_type,
                metadata_key,
                metadata_value,
                collected_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(detected_application_id, source_type, metadata_key)
            DO UPDATE SET
                id = excluded.id,
                metadata_value = excluded.metadata_value,
                collected_at = excluded.collected_at
            "#,
            params![
                metadata.id,
                metadata.detected_application_id,
                metadata.source_type,
                metadata.metadata_key,
                metadata.metadata_value,
                metadata.collected_at
            ],
        )?;

        Ok(())
    }

    /// Distinct `detected_application_id`s that already have at least one
    /// `application_metadata` row, used by
    /// `application_evidence_collection::backfill_missing_application_metadata`
    /// to find applications that predate the Tier-0 metadata collector and
    /// so have never had evidence collected at all.
    pub fn list_detected_application_ids_with_application_metadata(
        &self,
    ) -> rusqlite::Result<std::collections::BTreeSet<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT detected_application_id FROM application_metadata")?;
        let ids = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()?;

        Ok(ids)
    }

    pub fn list_application_metadata(
        &self,
        detected_application_id: &str,
    ) -> rusqlite::Result<Vec<ApplicationMetadataRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                id,
                detected_application_id,
                source_type,
                metadata_key,
                metadata_value,
                collected_at
            FROM application_metadata
            WHERE detected_application_id = ?1
            ORDER BY source_type, metadata_key, id
            "#,
        )?;

        let records = statement
            .query_map(params![detected_application_id], |row| {
                Ok(ApplicationMetadataRecord {
                    id: row.get(0)?,
                    detected_application_id: row.get(1)?,
                    source_type: row.get(2)?,
                    metadata_key: row.get(3)?,
                    metadata_value: row.get(4)?,
                    collected_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_documentation_source(
        &self,
        source: &DocumentationSourceRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO documentation_sources (
                id,
                detected_application_id,
                source_type,
                source_reference,
                title,
                collected_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(detected_application_id, source_type, source_reference)
            DO UPDATE SET
                id = excluded.id,
                title = excluded.title,
                collected_at = excluded.collected_at
            "#,
            params![
                source.id,
                source.detected_application_id,
                source.source_type,
                source.source_reference,
                source.title,
                source.collected_at
            ],
        )?;

        Ok(())
    }

    pub fn list_documentation_sources(
        &self,
        detected_application_id: &str,
    ) -> rusqlite::Result<Vec<DocumentationSourceRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                id,
                detected_application_id,
                source_type,
                source_reference,
                title,
                collected_at
            FROM documentation_sources
            WHERE detected_application_id = ?1
            ORDER BY source_type, source_reference, id
            "#,
        )?;

        let records = statement
            .query_map(params![detected_application_id], |row| {
                Ok(DocumentationSourceRecord {
                    id: row.get(0)?,
                    detected_application_id: row.get(1)?,
                    source_type: row.get(2)?,
                    source_reference: row.get(3)?,
                    title: row.get(4)?,
                    collected_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    /// Distinct `documentation_source_id`s that already have at least one
    /// `document_chunks` row, used by
    /// `document_knowledge::backfill_missing_document_index` to find
    /// documentation sources that were persisted before chunking was wired
    /// into the device-analysis scan step and so have never been indexed.
    pub fn list_documentation_source_ids_with_document_chunks(
        &self,
    ) -> rusqlite::Result<std::collections::BTreeSet<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT documentation_source_id FROM document_chunks")?;
        let ids = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()?;

        Ok(ids)
    }

    pub fn upsert_document_chunk(&self, chunk: &DocumentChunkRecord) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO document_chunks (
                id,
                documentation_source_id,
                detected_application_id,
                chunk_index,
                text,
                text_hash,
                parser_version,
                chunker_version,
                created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(documentation_source_id, parser_version, chunker_version, chunk_index)
            DO UPDATE SET
                id = excluded.id,
                detected_application_id = excluded.detected_application_id,
                text = excluded.text,
                text_hash = excluded.text_hash,
                created_at = excluded.created_at
            "#,
            params![
                chunk.id,
                chunk.documentation_source_id,
                chunk.detected_application_id,
                chunk.chunk_index,
                chunk.text,
                chunk.text_hash,
                chunk.parser_version,
                chunk.chunker_version,
                chunk.created_at
            ],
        )?;

        Ok(())
    }

    pub fn list_document_chunks_for_source(
        &self,
        documentation_source_id: &str,
    ) -> rusqlite::Result<Vec<DocumentChunkRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                id,
                documentation_source_id,
                detected_application_id,
                chunk_index,
                text,
                text_hash,
                parser_version,
                chunker_version,
                created_at
            FROM document_chunks
            WHERE documentation_source_id = ?1
            ORDER BY chunk_index, id
            "#,
        )?;

        let records = statement
            .query_map(params![documentation_source_id], document_chunk_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn delete_document_chunks_for_source_except(
        &self,
        documentation_source_id: &str,
        retained_chunk_ids: &[String],
    ) -> rusqlite::Result<usize> {
        if retained_chunk_ids.is_empty() {
            return self.connection.execute(
                "DELETE FROM document_chunks WHERE documentation_source_id = ?1",
                params![documentation_source_id],
            );
        }

        let placeholders = std::iter::repeat_n("?", retained_chunk_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "DELETE FROM document_chunks WHERE documentation_source_id = ? AND id NOT IN ({placeholders})"
        );
        let mut values = Vec::with_capacity(retained_chunk_ids.len() + 1);
        values.push(documentation_source_id.to_string());
        values.extend(retained_chunk_ids.iter().cloned());

        self.connection
            .execute(&sql, params_from_iter(values.iter()))
    }

    pub fn upsert_document_chunk_embedding(
        &self,
        embedding: &DocumentChunkEmbeddingRecord,
    ) -> rusqlite::Result<()> {
        let embedding_json = serde_json::to_string(&embedding.embedding)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;

        self.connection.execute(
            r#"
            INSERT INTO document_chunk_embeddings (
                document_chunk_id,
                embedding_model,
                model_version,
                embedding,
                source_text_hash,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(document_chunk_id, embedding_model, model_version)
            DO UPDATE SET
                embedding = excluded.embedding,
                source_text_hash = excluded.source_text_hash,
                updated_at = excluded.updated_at
            "#,
            params![
                embedding.document_chunk_id,
                embedding.embedding_model,
                embedding.model_version,
                embedding_json,
                embedding.source_text_hash,
                embedding.updated_at
            ],
        )?;

        Ok(())
    }

    pub fn get_document_chunk_embedding(
        &self,
        document_chunk_id: &str,
        embedding_model: &str,
        model_version: &str,
    ) -> rusqlite::Result<Option<DocumentChunkEmbeddingRecord>> {
        self.connection
            .query_row(
                r#"
                SELECT
                    document_chunk_id,
                    embedding_model,
                    model_version,
                    embedding,
                    source_text_hash,
                    updated_at
                FROM document_chunk_embeddings
                WHERE document_chunk_id = ?1
                    AND embedding_model = ?2
                    AND model_version = ?3
                "#,
                params![document_chunk_id, embedding_model, model_version],
                document_chunk_embedding_from_row,
            )
            .optional()
    }

    #[allow(dead_code)]
    pub fn list_document_chunk_embeddings_for_model(
        &self,
        embedding_model: &str,
        model_version: &str,
        detected_application_id: Option<&str>,
    ) -> rusqlite::Result<Vec<DocumentChunkEmbeddingJoinRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                dc.id,
                dc.documentation_source_id,
                dc.detected_application_id,
                dc.chunk_index,
                dc.text,
                dc.text_hash,
                dc.parser_version,
                dc.chunker_version,
                dc.created_at,
                ds.id,
                ds.detected_application_id,
                ds.source_type,
                ds.source_reference,
                ds.title,
                ds.collected_at,
                da.id,
                da.application_id,
                da.identifier,
                da.match_method,
                da.name,
                da.path,
                da.version,
                da.platform,
                da.detected_at,
                dce.document_chunk_id,
                dce.embedding_model,
                dce.model_version,
                dce.embedding,
                dce.source_text_hash,
                dce.updated_at
            FROM document_chunk_embeddings dce
            INNER JOIN document_chunks dc
                ON dc.id = dce.document_chunk_id
            INNER JOIN documentation_sources ds
                ON ds.id = dc.documentation_source_id
            INNER JOIN detected_applications da
                ON da.id = dc.detected_application_id
            WHERE dce.embedding_model = ?1
                AND dce.model_version = ?2
                AND (?3 IS NULL OR dc.detected_application_id = ?3)
            ORDER BY dc.detected_application_id, dc.documentation_source_id, dc.chunk_index
            "#,
        )?;

        let records = statement
            .query_map(
                params![embedding_model, model_version, detected_application_id],
                |row| {
                    Ok(DocumentChunkEmbeddingJoinRecord {
                        chunk: DocumentChunkRecord {
                            id: row.get(0)?,
                            documentation_source_id: row.get(1)?,
                            detected_application_id: row.get(2)?,
                            chunk_index: row.get(3)?,
                            text: row.get(4)?,
                            text_hash: row.get(5)?,
                            parser_version: row.get(6)?,
                            chunker_version: row.get(7)?,
                            created_at: row.get(8)?,
                        },
                        documentation_source: DocumentationSourceRecord {
                            id: row.get(9)?,
                            detected_application_id: row.get(10)?,
                            source_type: row.get(11)?,
                            source_reference: row.get(12)?,
                            title: row.get(13)?,
                            collected_at: row.get(14)?,
                        },
                        detected_application: DetectedApplicationRecord {
                            id: row.get(15)?,
                            application_id: row.get(16)?,
                            identifier: row.get(17)?,
                            match_method: row.get(18)?,
                            name: row.get(19)?,
                            path: row.get(20)?,
                            version: row.get(21)?,
                            platform: row.get(22)?,
                            detected_at: row.get(23)?,
                        },
                        embedding: document_chunk_embedding_from_offset(row, 24)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    /// Full-text search over `document_chunks_fts`. `fts_match_query` is an
    /// already-built FTS5 query expression (see `hybrid_retrieval`/
    /// `document_knowledge` for construction). Rows are ordered by
    /// `bm25(document_chunks_fts)` ascending, i.e. best match first, since
    /// SQLite's bm25() returns more-negative-is-better scores. `snippet`
    /// uses FTS5's `snippet()` to extract text around the actual matched
    /// passage within `dc.text`, rather than the caller having to fall back
    /// to the first N characters of a possibly-unrelated chunk.
    pub fn search_document_chunks_fts(
        &self,
        fts_match_query: &str,
        detected_application_id: Option<&str>,
        limit: usize,
    ) -> rusqlite::Result<Vec<DocumentChunkFtsMatchRecord>> {
        let mut statement = self.connection.prepare(&format!(
            r#"
            SELECT
                dc.id,
                dc.documentation_source_id,
                dc.detected_application_id,
                dc.chunk_index,
                dc.text,
                dc.text_hash,
                dc.parser_version,
                dc.chunker_version,
                dc.created_at,
                ds.id,
                ds.detected_application_id,
                ds.source_type,
                ds.source_reference,
                ds.title,
                ds.collected_at,
                da.id,
                da.application_id,
                da.identifier,
                da.match_method,
                da.name,
                da.path,
                da.version,
                da.platform,
                da.detected_at,
                bm25(document_chunks_fts) AS rank_score,
                snippet(document_chunks_fts, 1, '', '', '{ellipsis}', {max_tokens}) AS snippet
            FROM document_chunks_fts
            INNER JOIN document_chunks dc
                ON dc.id = document_chunks_fts.document_chunk_id
            INNER JOIN documentation_sources ds
                ON ds.id = dc.documentation_source_id
            INNER JOIN detected_applications da
                ON da.id = dc.detected_application_id
            WHERE document_chunks_fts MATCH ?1
                AND (?2 IS NULL OR dc.detected_application_id = ?2)
            ORDER BY rank_score
            LIMIT ?3
            "#,
            ellipsis = FTS_SNIPPET_ELLIPSIS,
            max_tokens = FTS_SNIPPET_MAX_TOKENS,
        ))?;

        let records = statement
            .query_map(
                params![fts_match_query, detected_application_id, limit as i64],
                |row| {
                    Ok(DocumentChunkFtsMatchRecord {
                        chunk: document_chunk_from_row(row)?,
                        documentation_source: DocumentationSourceRecord {
                            id: row.get(9)?,
                            detected_application_id: row.get(10)?,
                            source_type: row.get(11)?,
                            source_reference: row.get(12)?,
                            title: row.get(13)?,
                            collected_at: row.get(14)?,
                        },
                        detected_application: DetectedApplicationRecord {
                            id: row.get(15)?,
                            application_id: row.get(16)?,
                            identifier: row.get(17)?,
                            match_method: row.get(18)?,
                            name: row.get(19)?,
                            path: row.get(20)?,
                            version: row.get(21)?,
                            platform: row.get(22)?,
                            detected_at: row.get(23)?,
                        },
                        bm25_score: row.get(24)?,
                        snippet: row.get(25)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    /// Full-text search over `application_metadata_fts`. Same ordering and
    /// `snippet()` conventions as `search_document_chunks_fts`.
    pub fn search_application_metadata_fts(
        &self,
        fts_match_query: &str,
        detected_application_id: Option<&str>,
        limit: usize,
    ) -> rusqlite::Result<Vec<ApplicationMetadataFtsMatchRecord>> {
        let mut statement = self.connection.prepare(&format!(
            r#"
            SELECT
                am.id,
                am.detected_application_id,
                am.source_type,
                am.metadata_key,
                am.metadata_value,
                am.collected_at,
                da.id,
                da.application_id,
                da.identifier,
                da.match_method,
                da.name,
                da.path,
                da.version,
                da.platform,
                da.detected_at,
                bm25(application_metadata_fts) AS rank_score,
                snippet(application_metadata_fts, 1, '', '', '{ellipsis}', {max_tokens}) AS snippet
            FROM application_metadata_fts
            INNER JOIN application_metadata am
                ON am.id = application_metadata_fts.application_metadata_id
            INNER JOIN detected_applications da
                ON da.id = am.detected_application_id
            WHERE application_metadata_fts MATCH ?1
                AND (?2 IS NULL OR am.detected_application_id = ?2)
            ORDER BY rank_score
            LIMIT ?3
            "#,
            ellipsis = FTS_SNIPPET_ELLIPSIS,
            max_tokens = FTS_SNIPPET_MAX_TOKENS,
        ))?;

        let records = statement
            .query_map(
                params![fts_match_query, detected_application_id, limit as i64],
                |row| {
                    Ok(ApplicationMetadataFtsMatchRecord {
                        metadata: ApplicationMetadataRecord {
                            id: row.get(0)?,
                            detected_application_id: row.get(1)?,
                            source_type: row.get(2)?,
                            metadata_key: row.get(3)?,
                            metadata_value: row.get(4)?,
                            collected_at: row.get(5)?,
                        },
                        detected_application: DetectedApplicationRecord {
                            id: row.get(6)?,
                            application_id: row.get(7)?,
                            identifier: row.get(8)?,
                            match_method: row.get(9)?,
                            name: row.get(10)?,
                            path: row.get(11)?,
                            version: row.get(12)?,
                            platform: row.get(13)?,
                            detected_at: row.get(14)?,
                        },
                        bm25_score: row.get(15)?,
                        snippet: row.get(16)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    /// Full-text search over `capabilities_fts`, one row returned per
    /// distinct matching capability. Unlike `search_document_chunks_fts`/
    /// `search_application_metadata_fts`, a capability can have several FTS
    /// rows (canonical + one per locale + one per keyword, see
    /// `CAPABILITIES_FTS_SQL`), so a raw query can return the same
    /// `capability_id` more than once (e.g. its English keyword and its
    /// Ukrainian localization both matching). SQLite's FTS5 restricts
    /// `bm25()` to the top-level `SELECT` of a `MATCH` query -- it cannot be
    /// wrapped in `MIN(...)`/`GROUP BY`, even from a subquery ("unable to
    /// use function bm25 in the requested context") -- so the dedup-to-best-
    /// match-per-capability that `search_document_chunks_fts`'s callers get
    /// from the underlying data being 1:1 with rows happens here in Rust
    /// instead: rows already arrive best-first (`ORDER BY bm25(...)`), so
    /// keeping the first occurrence of each `capability_id` keeps its best
    /// score. `raw_limit` over-fetches so that this widening of {capability
    /// -> occurrences} still resolves to `limit` *distinct* capabilities.
    pub fn search_capabilities_fts(
        &self,
        fts_match_query: &str,
        limit: usize,
    ) -> rusqlite::Result<Vec<CapabilityFtsMatchRecord>> {
        let raw_limit = limit.saturating_mul(16).max(64);
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                c.id,
                c.name,
                c.description,
                bm25(capabilities_fts) AS rank_score
            FROM capabilities_fts
            INNER JOIN capabilities c ON c.id = capabilities_fts.capability_id
            WHERE capabilities_fts MATCH ?1
            ORDER BY rank_score
            LIMIT ?2
            "#,
        )?;

        let raw_records = statement
            .query_map(params![fts_match_query, raw_limit as i64], |row| {
                Ok(CapabilityFtsMatchRecord {
                    capability_id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    bm25_score: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut seen_capability_ids = std::collections::HashSet::with_capacity(limit);
        let mut records = Vec::with_capacity(limit);

        for record in raw_records {
            if records.len() >= limit {
                break;
            }
            if seen_capability_ids.insert(record.capability_id.clone()) {
                records.push(record);
            }
        }

        Ok(records)
    }

    pub fn delete_local_ai_document_chunk_evidence_for_source(
        &self,
        documentation_source_id: &str,
        inference_method: &str,
    ) -> rusqlite::Result<usize> {
        let prefix = format!("documentation_source:{documentation_source_id}:chunk:%");

        self.connection.execute(
            r#"
            DELETE FROM capability_evidence
            WHERE source_type = 'document_chunk'
                AND source_reference LIKE ?1
                AND inference_method = ?2
            "#,
            params![prefix, inference_method],
        )
    }

    pub fn delete_discovered_capabilities_without_evidence(&self) -> rusqlite::Result<usize> {
        self.connection.execute(
            r#"
            DELETE FROM capabilities
            WHERE origin = 'discovered'
                AND NOT EXISTS (
                    SELECT 1
                    FROM capability_evidence
                    WHERE capability_evidence.capability_id = capabilities.id
                )
            "#,
            [],
        )
    }

    pub fn upsert_capability_evidence(
        &self,
        evidence: &CapabilityEvidenceRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capability_evidence (
                id,
                detected_application_id,
                capability_id,
                source_type,
                source_reference,
                evidence_text,
                confidence,
                inference_method,
                collected_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(
                detected_application_id,
                capability_id,
                source_type,
                source_reference,
                inference_method
            )
            DO UPDATE SET
                id = excluded.id,
                evidence_text = excluded.evidence_text,
                confidence = excluded.confidence,
                collected_at = excluded.collected_at
            "#,
            params![
                evidence.id,
                evidence.detected_application_id,
                evidence.capability_id,
                evidence.source_type,
                evidence.source_reference,
                evidence.evidence_text,
                evidence.confidence,
                evidence.inference_method,
                evidence.collected_at
            ],
        )?;

        Ok(())
    }

    pub fn list_capability_evidence(
        &self,
        detected_application_id: &str,
    ) -> rusqlite::Result<Vec<CapabilityEvidenceRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                id,
                detected_application_id,
                capability_id,
                source_type,
                source_reference,
                evidence_text,
                confidence,
                inference_method,
                collected_at
            FROM capability_evidence
            WHERE detected_application_id = ?1
            ORDER BY capability_id, source_type, source_reference, inference_method, id
            "#,
        )?;

        let records = statement
            .query_map(params![detected_application_id], |row| {
                Ok(CapabilityEvidenceRecord {
                    id: row.get(0)?,
                    detected_application_id: row.get(1)?,
                    capability_id: row.get(2)?,
                    source_type: row.get(3)?,
                    source_reference: row.get(4)?,
                    evidence_text: row.get(5)?,
                    confidence: row.get(6)?,
                    inference_method: row.get(7)?,
                    collected_at: row.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn list_all_capability_evidence(&self) -> rusqlite::Result<Vec<CapabilityEvidenceRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                id,
                detected_application_id,
                capability_id,
                source_type,
                source_reference,
                evidence_text,
                confidence,
                inference_method,
                collected_at
            FROM capability_evidence
            ORDER BY detected_application_id, capability_id, source_type, source_reference, inference_method, id
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(CapabilityEvidenceRecord {
                    id: row.get(0)?,
                    detected_application_id: row.get(1)?,
                    capability_id: row.get(2)?,
                    source_type: row.get(3)?,
                    source_reference: row.get(4)?,
                    evidence_text: row.get(5)?,
                    confidence: row.get(6)?,
                    inference_method: row.get(7)?,
                    collected_at: row.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_capability_embedding(
        &self,
        embedding: &CapabilityEmbeddingRecord,
    ) -> rusqlite::Result<()> {
        let embedding_json = serde_json::to_string(&embedding.embedding)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;

        self.connection.execute(
            r#"
            INSERT INTO capability_embeddings (
                capability_id,
                embedding_model,
                model_version,
                embedding,
                source_text_hash,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(capability_id, embedding_model, model_version)
            DO UPDATE SET
                embedding = excluded.embedding,
                source_text_hash = excluded.source_text_hash,
                updated_at = excluded.updated_at
            "#,
            params![
                embedding.capability_id,
                embedding.embedding_model,
                embedding.model_version,
                embedding_json,
                embedding.source_text_hash,
                embedding.updated_at
            ],
        )?;

        Ok(())
    }

    pub fn get_capability_embedding(
        &self,
        capability_id: &str,
        embedding_model: &str,
        model_version: &str,
    ) -> rusqlite::Result<Option<CapabilityEmbeddingRecord>> {
        self.connection
            .query_row(
                r#"
                SELECT
                    capability_id,
                    embedding_model,
                    model_version,
                    embedding,
                    source_text_hash,
                    updated_at
                FROM capability_embeddings
                WHERE capability_id = ?1
                    AND embedding_model = ?2
                    AND model_version = ?3
                "#,
                params![capability_id, embedding_model, model_version],
                capability_embedding_from_row,
            )
            .optional()
    }

    pub fn list_capability_embeddings_for_model(
        &self,
        embedding_model: &str,
        model_version: &str,
    ) -> rusqlite::Result<Vec<CapabilityEmbeddingRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                capability_id,
                embedding_model,
                model_version,
                embedding,
                source_text_hash,
                updated_at
            FROM capability_embeddings
            WHERE embedding_model = ?1
                AND model_version = ?2
            ORDER BY capability_id
            "#,
        )?;

        let records = statement
            .query_map(params![embedding_model, model_version], |row| {
                capability_embedding_from_row(row)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn upsert_documentation_analysis_state(
        &self,
        state: &DocumentationAnalysisRecord,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO documentation_analysis_state (
                documentation_source_id,
                detected_application_id,
                source_content_hash,
                extraction_model,
                embedding_model,
                status,
                error,
                analyzed_at,
                proposal_count,
                evidence_count
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(documentation_source_id)
            DO UPDATE SET
                detected_application_id = excluded.detected_application_id,
                source_content_hash = excluded.source_content_hash,
                extraction_model = excluded.extraction_model,
                embedding_model = excluded.embedding_model,
                status = excluded.status,
                error = excluded.error,
                analyzed_at = excluded.analyzed_at,
                proposal_count = excluded.proposal_count,
                evidence_count = excluded.evidence_count
            "#,
            params![
                state.documentation_source_id,
                state.detected_application_id,
                state.source_content_hash,
                state.extraction_model,
                state.embedding_model,
                state.status,
                state.error,
                state.analyzed_at,
                state.proposal_count,
                state.evidence_count
            ],
        )?;

        Ok(())
    }

    pub fn get_documentation_analysis_state(
        &self,
        documentation_source_id: &str,
    ) -> rusqlite::Result<Option<DocumentationAnalysisRecord>> {
        self.connection
            .query_row(
                r#"
                SELECT
                    documentation_source_id,
                    detected_application_id,
                    source_content_hash,
                    extraction_model,
                    embedding_model,
                    status,
                    error,
                    analyzed_at,
                    proposal_count,
                    evidence_count
                FROM documentation_analysis_state
                WHERE documentation_source_id = ?1
                "#,
                params![documentation_source_id],
                documentation_analysis_from_row,
            )
            .optional()
    }

    pub fn list_documentation_analysis_states(
        &self,
    ) -> rusqlite::Result<Vec<DocumentationAnalysisRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                documentation_source_id,
                detected_application_id,
                source_content_hash,
                extraction_model,
                embedding_model,
                status,
                error,
                analyzed_at,
                proposal_count,
                evidence_count
            FROM documentation_analysis_state
            ORDER BY analyzed_at DESC, documentation_source_id
            "#,
        )?;

        let records = statement
            .query_map([], documentation_analysis_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn list_candidate_evidence_for_capability(
        &self,
        capability_id: &str,
        platform: &str,
    ) -> rusqlite::Result<Vec<CandidateEvidenceJoinRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                da.id,
                da.application_id,
                da.identifier,
                da.match_method,
                da.name,
                da.path,
                da.version,
                da.platform,
                da.detected_at,
                a.id,
                a.identifier,
                a.name,
                a.platform,
                a.is_system,
                a.is_free,
                a.is_local,
                ce.id,
                ce.detected_application_id,
                ce.capability_id,
                ce.source_type,
                ce.source_reference,
                ce.evidence_text,
                ce.confidence,
                ce.inference_method,
                ce.collected_at
            FROM capability_evidence ce
            INNER JOIN detected_applications da
                ON da.id = ce.detected_application_id
            LEFT JOIN applications a
                ON a.id = da.application_id
            WHERE ce.capability_id = ?1
                AND da.platform = ?2
            ORDER BY
                da.id ASC,
                ce.confidence DESC,
                ce.inference_method ASC,
                ce.source_type ASC,
                ce.source_reference ASC,
                ce.id ASC
            "#,
        )?;

        let records = statement
            .query_map(params![capability_id, platform], |row| {
                let catalog_application_id = row.get::<_, Option<String>>(9)?;

                let catalog_application = if let Some(id) = catalog_application_id {
                    Some(ApplicationRecord {
                        id,
                        identifier: row.get(10)?,
                        name: row.get(11)?,
                        platform: row.get(12)?,
                        is_system: i64_to_bool(row.get(13)?),
                        is_free: i64_to_bool(row.get(14)?),
                        is_local: i64_to_bool(row.get(15)?),
                    })
                } else {
                    None
                };

                Ok(CandidateEvidenceJoinRecord {
                    detected_application: DetectedApplicationRecord {
                        id: row.get(0)?,
                        application_id: row.get(1)?,
                        identifier: row.get(2)?,
                        match_method: row.get(3)?,
                        name: row.get(4)?,
                        path: row.get(5)?,
                        version: row.get(6)?,
                        platform: row.get(7)?,
                        detected_at: row.get(8)?,
                    },
                    catalog_application,
                    evidence: CapabilityEvidenceRecord {
                        id: row.get(16)?,
                        detected_application_id: row.get(17)?,
                        capability_id: row.get(18)?,
                        source_type: row.get(19)?,
                        source_reference: row.get(20)?,
                        evidence_text: row.get(21)?,
                        confidence: row.get(22)?,
                        inference_method: row.get(23)?,
                        collected_at: row.get(24)?,
                    },
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    #[cfg(test)]
    pub fn find_test_recommendations(
        &self,
        capability_id: &str,
        platform: Option<&str>,
        language: &str,
        limit: usize,
    ) -> rusqlite::Result<Vec<TestRecommendationRecord>> {
        let mut statement = self.connection.prepare(
            r#"
            SELECT
                a.id,
                a.identifier,
                a.name,
                a.platform,
                a.is_system,
                a.is_free,
                a.is_local,
                ac.capability_id,
                ac.confidence,
                ai.content
            FROM application_capabilities ac
            INNER JOIN applications a ON a.id = ac.application_id
            LEFT JOIN application_instructions ai
                ON ai.application_id = a.id
                AND ai.capability_id = ac.capability_id
                AND ai.language = ?3
            WHERE ac.capability_id = ?1
                AND (?2 IS NULL OR a.platform = ?2 OR a.platform = 'cross-platform')
            ORDER BY ac.confidence DESC, a.name ASC
            LIMIT ?4
            "#,
        )?;

        let records = statement
            .query_map(
                params![capability_id, platform, language, limit as i64],
                |row| {
                    Ok(TestRecommendationRecord {
                        application: ApplicationRecord {
                            id: row.get(0)?,
                            identifier: row.get(1)?,
                            name: row.get(2)?,
                            platform: row.get(3)?,
                            is_system: i64_to_bool(row.get(4)?),
                            is_free: i64_to_bool(row.get(5)?),
                            is_local: i64_to_bool(row.get(6)?),
                        },
                        capability_id: row.get(7)?,
                        confidence: row.get(8)?,
                        instruction_content: row.get(9)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn count_capabilities(&self) -> rusqlite::Result<i64> {
        self.count_rows("capabilities")
    }

    #[cfg(test)]
    pub fn count_capabilities_by_origin(&self, origin: &str) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COUNT(*) FROM capabilities WHERE origin = ?1",
            params![origin],
            |row| row.get(0),
        )
    }

    pub fn count_applications(&self) -> rusqlite::Result<i64> {
        self.count_rows("applications")
    }

    pub fn count_application_capabilities(&self) -> rusqlite::Result<i64> {
        self.count_rows("application_capabilities")
    }

    pub fn count_capability_examples(&self) -> rusqlite::Result<i64> {
        self.count_rows("capability_examples")
    }

    pub fn count_capability_examples_by_language(&self, language: &str) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COUNT(*) FROM capability_examples WHERE language = ?1",
            params![language],
            |row| row.get(0),
        )
    }

    pub fn count_application_instructions(&self) -> rusqlite::Result<i64> {
        self.count_rows("application_instructions")
    }

    pub fn count_detected_applications(&self) -> rusqlite::Result<i64> {
        self.count_rows("detected_applications")
    }

    pub fn count_application_metadata(&self) -> rusqlite::Result<i64> {
        self.count_rows("application_metadata")
    }

    pub fn count_documentation_sources(&self) -> rusqlite::Result<i64> {
        self.count_rows("documentation_sources")
    }

    #[cfg(test)]
    pub fn count_document_chunks(&self) -> rusqlite::Result<i64> {
        self.count_rows("document_chunks")
    }

    #[cfg(test)]
    pub fn count_document_chunk_embeddings_for_model(
        &self,
        embedding_model: &str,
        model_version: &str,
    ) -> rusqlite::Result<i64> {
        self.connection.query_row(
            r#"
            SELECT COUNT(*)
            FROM document_chunk_embeddings
            WHERE embedding_model = ?1
                AND model_version = ?2
            "#,
            params![embedding_model, model_version],
            |row| row.get(0),
        )
    }

    pub fn count_capability_evidence(&self) -> rusqlite::Result<i64> {
        self.count_rows("capability_evidence")
    }

    pub fn count_capability_embeddings_for_model(
        &self,
        embedding_model: &str,
        model_version: &str,
    ) -> rusqlite::Result<i64> {
        self.connection.query_row(
            r#"
            SELECT COUNT(*)
            FROM capability_embeddings
            WHERE embedding_model = ?1
                AND model_version = ?2
            "#,
            params![embedding_model, model_version],
            |row| row.get(0),
        )
    }

    #[cfg(test)]
    pub fn count_documentation_analysis_states_by_status(
        &self,
        status: &str,
    ) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COUNT(*) FROM documentation_analysis_state WHERE status = ?1",
            params![status],
            |row| row.get(0),
        )
    }

    #[cfg(test)]
    pub fn count_scan_state(&self) -> rusqlite::Result<i64> {
        self.count_rows("scan_state")
    }

    #[cfg(debug_assertions)]
    pub fn delete_capability_by_id(&self, capability_id: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "DELETE FROM capabilities WHERE id = ?1",
            params![capability_id],
        )?;

        Ok(())
    }

    #[cfg(debug_assertions)]
    pub fn delete_application_by_id(&self, application_id: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "DELETE FROM applications WHERE id = ?1",
            params![application_id],
        )?;

        Ok(())
    }

    fn count_rows(&self, table_name: &str) -> rusqlite::Result<i64> {
        let sql = match table_name {
            "application_capabilities" => "SELECT COUNT(*) FROM application_capabilities",
            "application_instructions" => "SELECT COUNT(*) FROM application_instructions",
            "application_metadata" => "SELECT COUNT(*) FROM application_metadata",
            "applications" => "SELECT COUNT(*) FROM applications",
            "capability_embeddings" => "SELECT COUNT(*) FROM capability_embeddings",
            "capabilities" => "SELECT COUNT(*) FROM capabilities",
            "capability_evidence" => "SELECT COUNT(*) FROM capability_evidence",
            "capability_examples" => "SELECT COUNT(*) FROM capability_examples",
            "detected_applications" => "SELECT COUNT(*) FROM detected_applications",
            "document_chunk_embeddings" => "SELECT COUNT(*) FROM document_chunk_embeddings",
            "document_chunks" => "SELECT COUNT(*) FROM document_chunks",
            "documentation_analysis_state" => "SELECT COUNT(*) FROM documentation_analysis_state",
            "documentation_sources" => "SELECT COUNT(*) FROM documentation_sources",
            "scan_state" => "SELECT COUNT(*) FROM scan_state",
            _ => unreachable!("unsupported table count requested"),
        };

        self.connection.query_row(sql, [], |row| row.get(0))
    }
}

fn bool_to_i64(value: bool) -> i64 {
    if value {
        1
    } else {
        0
    }
}

fn i64_to_bool(value: i64) -> bool {
    value != 0
}

#[cfg(test)]
fn capability_io_direction_from_str(value: &str) -> CapabilityIoDirection {
    match value {
        "accepts" => CapabilityIoDirection::Accepts,
        "provides" => CapabilityIoDirection::Provides,
        other => unreachable!("unexpected capability_io direction {other:?}"),
    }
}

fn document_chunk_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentChunkRecord> {
    Ok(DocumentChunkRecord {
        id: row.get(0)?,
        documentation_source_id: row.get(1)?,
        detected_application_id: row.get(2)?,
        chunk_index: row.get(3)?,
        text: row.get(4)?,
        text_hash: row.get(5)?,
        parser_version: row.get(6)?,
        chunker_version: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn document_chunk_embedding_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<DocumentChunkEmbeddingRecord> {
    document_chunk_embedding_from_offset(row, 0)
}

fn document_chunk_embedding_from_offset(
    row: &rusqlite::Row<'_>,
    offset: usize,
) -> rusqlite::Result<DocumentChunkEmbeddingRecord> {
    let embedding_json: String = row.get(offset + 3)?;
    let embedding = serde_json::from_str::<Vec<f32>>(&embedding_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(offset + 3, Type::Text, Box::new(error))
    })?;

    Ok(DocumentChunkEmbeddingRecord {
        document_chunk_id: row.get(offset)?,
        embedding_model: row.get(offset + 1)?,
        model_version: row.get(offset + 2)?,
        embedding,
        source_text_hash: row.get(offset + 4)?,
        updated_at: row.get(offset + 5)?,
    })
}

fn capability_embedding_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<CapabilityEmbeddingRecord> {
    let embedding_json: String = row.get(3)?;
    let embedding = serde_json::from_str::<Vec<f32>>(&embedding_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(3, Type::Text, Box::new(error))
    })?;

    Ok(CapabilityEmbeddingRecord {
        capability_id: row.get(0)?,
        embedding_model: row.get(1)?,
        model_version: row.get(2)?,
        embedding,
        source_text_hash: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn documentation_analysis_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<DocumentationAnalysisRecord> {
    Ok(DocumentationAnalysisRecord {
        documentation_source_id: row.get(0)?,
        detected_application_id: row.get(1)?,
        source_content_hash: row.get(2)?,
        extraction_model: row.get(3)?,
        embedding_model: row.get(4)?,
        status: row.get(5)?,
        error: row.get(6)?,
        analyzed_at: row.get(7)?,
        proposal_count: row.get(8)?,
        evidence_count: row.get(9)?,
    })
}

#[cfg(test)]
mod tests;
