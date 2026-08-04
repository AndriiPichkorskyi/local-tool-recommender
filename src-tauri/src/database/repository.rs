use std::path::Path;

use rusqlite::{params, Connection};

use super::models::{ApplicationRecord, CapabilityRecord};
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
