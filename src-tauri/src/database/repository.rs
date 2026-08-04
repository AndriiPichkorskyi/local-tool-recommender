use std::path::Path;

use rusqlite::{params, Connection};

use super::models::{
    ApplicationCapabilityRecord, ApplicationInstructionRecord, ApplicationRecord,
    CapabilityExampleRecord, CapabilityRecord, TestRecommendationRecord,
};
use super::schema;
use super::DatabaseResult;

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

    pub fn upsert_capability(&self, capability: &CapabilityRecord) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO capabilities (id, name, description)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description
            "#,
            params![capability.id, capability.name, capability.description],
        )?;

        Ok(())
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

    pub fn upsert_application(&self, application: &ApplicationRecord) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"
            INSERT INTO applications (id, name, platform, is_system, is_free, is_local)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                platform = excluded.platform,
                is_system = excluded.is_system,
                is_free = excluded.is_free,
                is_local = excluded.is_local
            "#,
            params![
                application.id,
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
            SELECT id, name, platform, is_system, is_free, is_local
            FROM applications
            ORDER BY id
            "#,
        )?;

        let records = statement
            .query_map([], |row| {
                Ok(ApplicationRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    platform: row.get(2)?,
                    is_system: i64_to_bool(row.get(3)?),
                    is_free: i64_to_bool(row.get(4)?),
                    is_local: i64_to_bool(row.get(5)?),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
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
                            name: row.get(1)?,
                            platform: row.get(2)?,
                            is_system: i64_to_bool(row.get(3)?),
                            is_free: i64_to_bool(row.get(4)?),
                            is_local: i64_to_bool(row.get(5)?),
                        },
                        capability_id: row.get(6)?,
                        confidence: row.get(7)?,
                        instruction_content: row.get(8)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(records)
    }

    pub fn count_capabilities(&self) -> rusqlite::Result<i64> {
        self.count_rows("capabilities")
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
            "applications" => "SELECT COUNT(*) FROM applications",
            "capabilities" => "SELECT COUNT(*) FROM capabilities",
            "capability_examples" => "SELECT COUNT(*) FROM capability_examples",
            "detected_applications" => "SELECT COUNT(*) FROM detected_applications",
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
mod tests {
    use super::*;

    #[test]
    fn migrations_and_repository_round_trip_records() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let capability = CapabilityRecord {
            id: "video.compress".to_string(),
            name: "Compress video".to_string(),
            description: "Reduce video file size locally.".to_string(),
        };

        repository.upsert_capability(&capability)?;
        repository.upsert_capability(&CapabilityRecord {
            description: "Reduce video file size with a local tool.".to_string(),
            ..capability.clone()
        })?;

        let capabilities = repository.list_capabilities()?;

        assert_eq!(capabilities.len(), 1);
        assert_eq!(
            capabilities[0].description,
            "Reduce video file size with a local tool."
        );

        let application = ApplicationRecord {
            id: "quicktime-player".to_string(),
            name: "QuickTime Player".to_string(),
            platform: "macos".to_string(),
            is_system: true,
            is_free: true,
            is_local: true,
        };

        repository.upsert_application(&application)?;
        repository.upsert_application(&ApplicationRecord {
            name: "QuickTime".to_string(),
            ..application.clone()
        })?;

        let applications = repository.list_applications()?;

        assert_eq!(applications.len(), 1);
        assert_eq!(applications[0].name, "QuickTime");
        assert!(applications[0].is_system);
        assert!(applications[0].is_free);
        assert!(applications[0].is_local);

        Ok(())
    }
}
