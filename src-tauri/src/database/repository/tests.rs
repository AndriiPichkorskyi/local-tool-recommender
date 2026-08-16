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
        identifier: Some("com.apple.QuickTimePlayerX".to_string()),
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
    assert_eq!(
        applications[0].identifier.as_deref(),
        Some("com.apple.QuickTimePlayerX")
    );
    assert_eq!(applications[0].name, "QuickTime");
    assert!(applications[0].is_system);
    assert!(applications[0].is_free);
    assert!(applications[0].is_local);

    Ok(())
}

#[test]
fn migrations_create_metadata_documentation_and_evidence_schema() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    assert_eq!(schema_version(&repository)?, 12);
    assert!(table_column_exists(
        &repository,
        "applications",
        "identifier"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_applications_platform_identifier"
    )?);
    assert!(table_column_exists(
        &repository,
        "detected_applications",
        "identifier"
    )?);
    assert!(table_column_exists(
        &repository,
        "detected_applications",
        "match_method"
    )?);
    assert!(table_column_exists(&repository, "capabilities", "origin")?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "document_chunks"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "document_chunk_embeddings"
    )?);
    assert!(table_column_exists(
        &repository,
        "capabilities",
        "created_at"
    )?);
    assert!(table_column_exists(
        &repository,
        "capabilities",
        "updated_at"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "application_metadata"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "documentation_sources"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "capability_evidence"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "capability_embeddings"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "documentation_analysis_state"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_capability_embeddings_model"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_documentation_analysis_detected_application_id"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_application_metadata_detected_application_id"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_documentation_sources_detected_application_id"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_capability_evidence_detected_application_id"
    )?);
    assert!(sqlite_object_exists(&repository, "table", "scan_state")?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "application_settings"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "document_chunks_fts"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "application_metadata_fts"
    )?);
    assert!(table_column_exists(
        &repository,
        "capabilities",
        "source_application"
    )?);
    assert!(table_column_exists(
        &repository,
        "capabilities",
        "category"
    )?);
    assert!(sqlite_object_exists(&repository, "table", "capability_io")?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "capability_localizations"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "capabilities_fts"
    )?);

    Ok(())
}

#[test]
fn document_chunks_fts_stays_in_sync_with_document_chunks() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-preview-help",
        "detected-preview",
        "local_html",
        "/Applications/Preview.app/Contents/Resources/help.html",
        None,
    ))?;
    let chunk = document_chunk(
        "chunk-microphone",
        "docs-preview-help",
        "detected-preview",
        0,
        "Record audio from the built-in microphone.",
    );
    repository.upsert_document_chunk(&chunk)?;

    let hits = repository.search_document_chunks_fts("\"microphone\"*", None, 5)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].chunk.id, "chunk-microphone");
    assert_eq!(hits[0].detected_application.id, "detected-preview");
    assert!(hits[0].bm25_score <= 0.0);

    let mut updated = chunk.clone();
    updated.text = "Export the current document as a PDF.".to_string();
    updated.text_hash = "updated-hash".to_string();
    repository.upsert_document_chunk(&updated)?;

    assert!(repository
        .search_document_chunks_fts("\"microphone\"*", None, 5)?
        .is_empty());
    assert_eq!(
        repository
            .search_document_chunks_fts("\"pdf\"*", None, 5)?
            .len(),
        1
    );

    repository.delete_document_chunks_for_source_except("docs-preview-help", &[])?;
    assert!(repository
        .search_document_chunks_fts("\"pdf\"*", None, 5)?
        .is_empty());

    Ok(())
}

#[test]
fn document_chunks_fts_backfill_is_idempotent() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-preview-help",
        "detected-preview",
        "local_html",
        "/Applications/Preview.app/Contents/Resources/help.html",
        None,
    ))?;
    repository.upsert_document_chunk(&document_chunk(
        "chunk-microphone",
        "docs-preview-help",
        "detected-preview",
        0,
        "Record audio from the built-in microphone.",
    ))?;

    schema::run_migrations(&repository.connection)?;
    schema::run_migrations(&repository.connection)?;

    assert_eq!(
        repository
            .search_document_chunks_fts("\"microphone\"*", None, 5)?
            .len(),
        1
    );

    Ok(())
}

#[test]
fn application_metadata_fts_stays_in_sync_and_backfills_idempotently() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-quicktime"))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-mic-usage",
        "detected-quicktime",
        "info_plist",
        "NSMicrophoneUsageDescription",
        "QuickTime Player needs microphone access to record audio.",
    ))?;

    let hits = repository.search_application_metadata_fts("\"microphone\"*", None, 5)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].detected_application.id, "detected-quicktime");
    assert!(hits[0].bm25_score <= 0.0);

    schema::run_migrations(&repository.connection)?;
    schema::run_migrations(&repository.connection)?;
    assert_eq!(
        repository
            .search_application_metadata_fts("\"microphone\"*", None, 5)?
            .len(),
        1
    );

    repository.connection.execute(
        "DELETE FROM application_metadata WHERE id = 'metadata-mic-usage'",
        [],
    )?;
    assert!(repository
        .search_application_metadata_fts("\"microphone\"*", None, 5)?
        .is_empty());

    Ok(())
}

#[test]
fn capabilities_fts_indexes_canonical_localized_and_keyword_text() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    repository.upsert_automator_capability(&AutomatorCapabilityRecord {
        id: "automator:take-screenshot".to_string(),
        name: "Take Screenshot".to_string(),
        description: "This action takes a screenshot of your computer.".to_string(),
        source_application: Some("System".to_string()),
        category: Some("AMCategoryUtilities".to_string()),
    })?;

    // Canonical English text matches before any localization/keyword exists.
    let canonical_hits = repository.search_capabilities_fts("\"screenshot\"*", 5)?;
    assert_eq!(canonical_hits.len(), 1);
    assert_eq!(canonical_hits[0].capability_id, "automator:take-screenshot");
    assert_eq!(canonical_hits[0].name, "Take Screenshot");

    // A Ukrainian query has no shared tokens with the canonical English text.
    assert!(repository
        .search_capabilities_fts("\"знімок\"*", 5)?
        .is_empty());

    repository.upsert_capability_localization(&CapabilityLocalizationRecord {
        capability_id: "automator:take-screenshot".to_string(),
        locale: "uk".to_string(),
        name: "Зробити знімок екрана".to_string(),
        description: "Ця дія створює знімок екрана вашого компʼютера.".to_string(),
    })?;

    let localized_hits = repository.search_capabilities_fts("\"знімок\"*", 5)?;
    assert_eq!(
        localized_hits.len(),
        1,
        "adding a locale should make it lexically searchable"
    );
    assert_eq!(localized_hits[0].capability_id, "automator:take-screenshot");
    // The FTS row that actually matched was the localization, but the
    // capability is still reported under its canonical English identity.
    assert_eq!(localized_hits[0].name, "Take Screenshot");

    repository.upsert_capability_example(&CapabilityExampleRecord {
        id: "example-mic".to_string(),
        capability_id: "automator:take-screenshot".to_string(),
        text: "мікрофон".to_string(),
        language: "uk".to_string(),
    })?;
    assert_eq!(
        repository
            .search_capabilities_fts("\"мікрофон\"*", 5)?
            .len(),
        1,
        "a keyword row should be independently searchable"
    );

    // Deleting one source row removes only that row's contribution, not the
    // whole capability's FTS presence.
    repository.connection.execute(
        "DELETE FROM capability_localizations WHERE capability_id = 'automator:take-screenshot'",
        [],
    )?;
    assert!(repository
        .search_capabilities_fts("\"знімок\"*", 5)?
        .is_empty());
    assert_eq!(
        repository
            .search_capabilities_fts("\"screenshot\"*", 5)?
            .len(),
        1,
        "canonical text should still be indexed after the localization row is removed"
    );
    assert_eq!(
        repository
            .search_capabilities_fts("\"мікрофон\"*", 5)?
            .len(),
        1,
        "the unrelated keyword row should be unaffected"
    );

    // Re-running migrations (the backfill path) must not duplicate rows.
    schema::run_migrations(&repository.connection)?;
    schema::run_migrations(&repository.connection)?;
    assert_eq!(
        repository
            .search_capabilities_fts("\"screenshot\"*", 5)?
            .len(),
        1
    );

    Ok(())
}

#[test]
fn migrations_add_matching_columns_to_existing_tables() -> DatabaseResult<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        r#"
        PRAGMA foreign_keys = ON;

        CREATE TABLE schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE applications (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            platform TEXT NOT NULL,
            is_system INTEGER NOT NULL CHECK (is_system IN (0, 1)),
            is_free INTEGER NOT NULL CHECK (is_free IN (0, 1)),
            is_local INTEGER NOT NULL CHECK (is_local IN (0, 1))
        );

        CREATE TABLE detected_applications (
            id TEXT PRIMARY KEY,
            application_id TEXT,
            name TEXT NOT NULL,
            path TEXT NOT NULL,
            version TEXT,
            platform TEXT NOT NULL,
            detected_at TEXT NOT NULL,
            FOREIGN KEY (application_id) REFERENCES applications(id) ON DELETE SET NULL
        );

        INSERT INTO schema_migrations (version) VALUES (3);
        "#,
    )?;

    schema::run_migrations(&connection)?;

    let repository = Repository { connection };

    assert_eq!(schema_version(&repository)?, 12);
    assert!(table_column_exists(
        &repository,
        "applications",
        "identifier"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "index",
        "idx_applications_platform_identifier"
    )?);
    assert!(table_column_exists(
        &repository,
        "detected_applications",
        "identifier"
    )?);
    assert!(table_column_exists(
        &repository,
        "detected_applications",
        "match_method"
    )?);
    assert!(table_column_exists(&repository, "capabilities", "origin")?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "capability_embeddings"
    )?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "documentation_analysis_state"
    )?);

    repository.upsert_detected_application(&detected_application("detected-preview"))?;

    let persisted = repository.list_persisted_detected_applications()?;

    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].detected_application.match_method, "unmatched");
    assert!(sqlite_object_exists(&repository, "table", "scan_state")?);
    assert!(sqlite_object_exists(
        &repository,
        "table",
        "application_settings"
    )?);

    Ok(())
}

#[test]
fn application_settings_round_trip_by_key() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    assert_eq!(
        repository.get_application_setting("local_model.selected_model")?,
        None
    );

    repository.upsert_application_setting("local_model.selected_model", "qwen3:0.6b")?;
    repository.upsert_application_setting("local_model.selected_model", "qwen3:1.7b")?;

    assert_eq!(
        repository.get_application_setting("local_model.selected_model")?,
        Some("qwen3:1.7b".to_string())
    );

    Ok(())
}

#[test]
fn application_metadata_round_trips_for_detected_application() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-preview-bundle-id",
        "detected-preview",
        "info_plist",
        "bundle_identifier",
        "com.apple.Preview",
    ))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-preview-bundle-id-updated",
        "detected-preview",
        "info_plist",
        "bundle_identifier",
        "com.apple.preview",
    ))?;

    let metadata = repository.list_application_metadata("detected-preview")?;

    assert_eq!(metadata.len(), 1);
    assert_eq!(metadata[0].id, "metadata-preview-bundle-id-updated");
    assert_eq!(metadata[0].source_type, "info_plist");
    assert_eq!(metadata[0].metadata_key, "bundle_identifier");
    assert_eq!(metadata[0].metadata_value, "com.apple.preview");
    assert_eq!(repository.count_application_metadata()?, 1);

    Ok(())
}

#[test]
fn application_metadata_for_different_detected_applications_stays_separate() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_detected_application(&detected_application("detected-quicktime"))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-preview-bundle-id",
        "detected-preview",
        "info_plist",
        "bundle_identifier",
        "com.apple.Preview",
    ))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-quicktime-bundle-id",
        "detected-quicktime",
        "info_plist",
        "bundle_identifier",
        "com.apple.QuickTimePlayerX",
    ))?;

    let preview_metadata = repository.list_application_metadata("detected-preview")?;
    let quicktime_metadata = repository.list_application_metadata("detected-quicktime")?;

    assert_eq!(preview_metadata.len(), 1);
    assert_eq!(quicktime_metadata.len(), 1);
    assert_eq!(
        preview_metadata[0].metadata_value,
        "com.apple.Preview".to_string()
    );
    assert_eq!(
        quicktime_metadata[0].metadata_value,
        "com.apple.QuickTimePlayerX".to_string()
    );

    Ok(())
}

#[test]
fn documentation_source_round_trips_for_detected_application() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-preview-help",
        "detected-preview",
        "macos_help_book",
        "com.apple.Preview.help",
        Some("Preview Help"),
    ))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-preview-help-updated",
        "detected-preview",
        "macos_help_book",
        "com.apple.Preview.help",
        Some("Preview User Guide"),
    ))?;

    let sources = repository.list_documentation_sources("detected-preview")?;

    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].id, "docs-preview-help-updated");
    assert_eq!(sources[0].source_type, "macos_help_book");
    assert_eq!(sources[0].source_reference, "com.apple.Preview.help");
    assert_eq!(sources[0].title.as_deref(), Some("Preview User Guide"));
    assert_eq!(repository.count_documentation_sources()?, 1);

    Ok(())
}

#[test]
fn dynamic_capability_metadata_embedding_and_analysis_state_round_trip() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_capability_with_origin(
        &CapabilityRecord {
            id: "discovered.transcribe_audio".to_string(),
            name: "Transcribe audio".to_string(),
            description: "Convert spoken audio into text.".to_string(),
        },
        "discovered",
    )?;
    repository.upsert_detected_application(&detected_application("detected-audio"))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-audio-help",
        "detected-audio",
        "local_help",
        "fixture",
        Some("Audio Help"),
    ))?;

    repository.upsert_capability_embedding(&CapabilityEmbeddingRecord {
        capability_id: "discovered.transcribe_audio".to_string(),
        embedding_model: "qwen3-embedding:0.6b".to_string(),
        model_version: "qwen3-embedding:0.6b".to_string(),
        embedding: vec![0.1, 0.2, 0.3],
        source_text_hash: "hash-a".to_string(),
        updated_at: "2026-08-11 12:00:00".to_string(),
    })?;
    repository.upsert_documentation_analysis_state(&DocumentationAnalysisRecord {
        documentation_source_id: "docs-audio-help".to_string(),
        detected_application_id: "detected-audio".to_string(),
        source_content_hash: "source-hash".to_string(),
        extraction_model: "qwen3:1.7b".to_string(),
        embedding_model: "qwen3-embedding:0.6b".to_string(),
        status: "succeeded".to_string(),
        error: None,
        analyzed_at: "2026-08-11 12:00:00".to_string(),
        proposal_count: 1,
        evidence_count: 1,
    })?;

    let details = repository.list_capability_details()?;
    let capability = repository
        .get_capability("discovered.transcribe_audio")?
        .expect("discovered capability should be readable");
    let embedding = repository
        .get_capability_embedding(
            "discovered.transcribe_audio",
            "qwen3-embedding:0.6b",
            "qwen3-embedding:0.6b",
        )?
        .expect("embedding should round trip");
    let analysis = repository
        .get_documentation_analysis_state("docs-audio-help")?
        .expect("analysis state should round trip");

    assert_eq!(details[0].origin, "discovered");
    assert_eq!(capability.name, "Transcribe audio");
    assert_eq!(repository.count_capabilities_by_origin("discovered")?, 1);
    assert_eq!(embedding.embedding, vec![0.1, 0.2, 0.3]);
    assert_eq!(
        repository.count_capability_embeddings_for_model(
            "qwen3-embedding:0.6b",
            "qwen3-embedding:0.6b",
        )?,
        1
    );
    assert_eq!(analysis.status, "succeeded");
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("succeeded")?,
        1
    );

    Ok(())
}

#[test]
fn capability_evidence_round_trips_for_detected_application() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_capability(&CapabilityRecord {
        id: "image.convert".to_string(),
        name: "Convert image".to_string(),
        description: "Convert image formats.".to_string(),
    })?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_capability_evidence(&capability_evidence(
        "evidence-preview-export",
        "detected-preview",
        "image.convert",
        "documentation",
        "docs-preview-help",
        "Preview can export images to multiple formats.",
        0.82,
        "documentation_rule",
    ))?;
    repository.upsert_capability_evidence(&capability_evidence(
        "evidence-preview-export-updated",
        "detected-preview",
        "image.convert",
        "documentation",
        "docs-preview-help",
        "Preview documentation describes image export to multiple formats.",
        0.86,
        "documentation_rule",
    ))?;

    let evidence = repository.list_capability_evidence("detected-preview")?;

    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].id, "evidence-preview-export-updated");
    assert_eq!(evidence[0].capability_id, "image.convert");
    assert_eq!(evidence[0].source_reference, "docs-preview-help");
    assert_eq!(evidence[0].confidence, 0.86);
    assert_eq!(repository.count_capability_evidence()?, 1);

    Ok(())
}

#[test]
fn automator_capability_round_trips_with_io_edges_and_localization() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    repository.upsert_automator_capability(&AutomatorCapabilityRecord {
        id: "automator:take-screenshot".to_string(),
        name: "Take Screenshot".to_string(),
        description: "This action takes a screenshot of your computer.".to_string(),
        source_application: Some("System".to_string()),
        category: Some("AMCategoryUtilities".to_string()),
    })?;
    repository.upsert_capability_io(&CapabilityIoRecord {
        capability_id: "automator:take-screenshot".to_string(),
        direction: CapabilityIoDirection::Provides,
        uti_type: "public.image".to_string(),
    })?;
    repository.upsert_capability_io(&CapabilityIoRecord {
        capability_id: "automator:take-screenshot".to_string(),
        direction: CapabilityIoDirection::Accepts,
        uti_type: "public.image".to_string(),
    })?;
    repository.upsert_capability_localization(&CapabilityLocalizationRecord {
        capability_id: "automator:take-screenshot".to_string(),
        locale: "uk".to_string(),
        name: "Зробити знімок екрана".to_string(),
        description: "Ця дія створює знімок екрана вашого компʼютера.".to_string(),
    })?;

    let capability = repository
        .list_capability_details()?
        .into_iter()
        .find(|capability| capability.id == "automator:take-screenshot")
        .expect("automator capability should be persisted");

    assert_eq!(capability.origin, "automator");
    assert_eq!(repository.count_capabilities_by_origin("automator")?, 1);

    let io = repository.list_capability_io("automator:take-screenshot")?;
    assert_eq!(io.len(), 2);
    assert!(io
        .iter()
        .any(|edge| edge.direction == CapabilityIoDirection::Provides
            && edge.uti_type == "public.image"));
    assert!(io
        .iter()
        .any(|edge| edge.direction == CapabilityIoDirection::Accepts
            && edge.uti_type == "public.image"));

    let localizations = repository.list_capability_localizations("automator:take-screenshot")?;
    assert_eq!(localizations.len(), 1);
    assert_eq!(localizations[0].locale, "uk");
    assert_eq!(localizations[0].name, "Зробити знімок екрана");

    // Re-upserting the same io edge is idempotent, not a duplicate row.
    repository.upsert_capability_io(&CapabilityIoRecord {
        capability_id: "automator:take-screenshot".to_string(),
        direction: CapabilityIoDirection::Provides,
        uti_type: "public.image".to_string(),
    })?;
    assert_eq!(
        repository
            .list_capability_io("automator:take-screenshot")?
            .len(),
        2
    );

    repository.delete_capability_by_id("automator:take-screenshot")?;

    assert!(repository
        .list_capability_io("automator:take-screenshot")?
        .is_empty());
    assert!(repository
        .list_capability_localizations("automator:take-screenshot")?
        .is_empty());

    Ok(())
}

#[test]
fn automator_capability_refresh_is_a_full_replace_by_origin() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    repository.upsert_capability(&CapabilityRecord {
        id: "video.compress".to_string(),
        name: "Compress video".to_string(),
        description: "Reduce video file size locally.".to_string(),
    })?;
    repository.upsert_automator_capability(&AutomatorCapabilityRecord {
        id: "automator:take-screenshot".to_string(),
        name: "Take Screenshot".to_string(),
        description: "This action takes a screenshot of your computer.".to_string(),
        source_application: Some("System".to_string()),
        category: Some("AMCategoryUtilities".to_string()),
    })?;
    repository.upsert_capability_io(&CapabilityIoRecord {
        capability_id: "automator:take-screenshot".to_string(),
        direction: CapabilityIoDirection::Provides,
        uti_type: "public.image".to_string(),
    })?;

    let deleted = repository.delete_capabilities_by_origin("automator")?;

    assert_eq!(deleted, 1);
    assert_eq!(repository.count_capabilities_by_origin("automator")?, 0);
    assert_eq!(repository.count_capabilities_by_origin("seeded")?, 1);
    assert!(repository
        .list_capability_io("automator:take-screenshot")?
        .is_empty());

    Ok(())
}

#[test]
fn collected_application_data_cleanup_is_platform_scoped() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_capability(&CapabilityRecord {
        id: "image.convert".to_string(),
        name: "Convert image".to_string(),
        description: "Convert image formats.".to_string(),
    })?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;

    let mut windows_application = detected_application("detected-paint");
    windows_application.platform = "windows".to_string();
    windows_application.path = "C:\\Program Files\\Paint\\Paint.exe".to_string();
    repository.upsert_detected_application(&windows_application)?;

    repository.upsert_application_metadata(&application_metadata(
        "metadata-preview-bundle-id",
        "detected-preview",
        "info_plist",
        "bundle_identifier",
        "com.apple.Preview",
    ))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-preview-help",
        "detected-preview",
        "macos_help_book",
        "com.apple.Preview.help",
        Some("Preview Help"),
    ))?;
    repository.upsert_capability_evidence(&capability_evidence(
        "evidence-preview-export",
        "detected-preview",
        "image.convert",
        "documentation",
        "docs-preview-help",
        "Preview can export images.",
        0.86,
        "documentation_rule",
    ))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-paint-id",
        "detected-paint",
        "registry",
        "display_name",
        "Paint",
    ))?;
    repository.upsert_documentation_source(&documentation_source(
        "docs-paint-help",
        "detected-paint",
        "local_help",
        "paint-help",
        Some("Paint Help"),
    ))?;
    repository.upsert_capability_evidence(&capability_evidence(
        "evidence-paint-export",
        "detected-paint",
        "image.convert",
        "documentation",
        "docs-paint-help",
        "Paint can save images.",
        0.86,
        "documentation_rule",
    ))?;

    repository.delete_collected_application_data_for_platform("macos")?;

    assert!(repository
        .list_application_metadata("detected-preview")?
        .is_empty());
    assert!(repository
        .list_documentation_sources("detected-preview")?
        .is_empty());
    assert!(repository
        .list_capability_evidence("detected-preview")?
        .is_empty());
    assert_eq!(
        repository
            .list_application_metadata("detected-paint")?
            .len(),
        1
    );
    assert_eq!(
        repository
            .list_documentation_sources("detected-paint")?
            .len(),
        1
    );
    assert_eq!(
        repository.list_capability_evidence("detected-paint")?.len(),
        1
    );

    Ok(())
}

#[test]
fn metadata_documentation_and_evidence_foreign_keys_are_enforced() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    assert!(repository
        .upsert_application_metadata(&application_metadata(
            "metadata-missing",
            "missing-detected-application",
            "info_plist",
            "bundle_identifier",
            "com.example.Missing",
        ))
        .is_err());
    assert!(repository
        .upsert_documentation_source(&documentation_source(
            "docs-missing",
            "missing-detected-application",
            "local_html",
            "/Applications/Missing.app/Contents/Resources/help.html",
            None,
        ))
        .is_err());

    repository.upsert_detected_application(&detected_application("detected-preview"))?;

    assert!(repository
        .upsert_capability_evidence(&capability_evidence(
            "evidence-missing-capability",
            "detected-preview",
            "missing.capability",
            "metadata",
            "metadata-preview",
            "A missing capability should violate the foreign key.",
            0.50,
            "metadata_rule",
        ))
        .is_err());

    Ok(())
}

#[test]
fn repeated_schema_initialization_is_safe_for_new_tables() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_detected_application(&detected_application("detected-preview"))?;
    repository.upsert_application_metadata(&application_metadata(
        "metadata-preview-bundle-id",
        "detected-preview",
        "info_plist",
        "bundle_identifier",
        "com.apple.Preview",
    ))?;

    schema::run_migrations(&repository.connection)?;
    schema::run_migrations(&repository.connection)?;

    assert_eq!(schema_version(&repository)?, 12);
    assert_eq!(repository.count_detected_applications()?, 1);
    assert_eq!(repository.count_application_metadata()?, 1);

    Ok(())
}

#[test]
fn scan_state_round_trips_per_platform() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;

    repository.upsert_scan_state(&ScanStateRecord {
        platform: "macos".to_string(),
        last_successful_scan_at: "2026-08-08 10:00:00".to_string(),
        scanner_version: 1,
    })?;
    repository.upsert_scan_state(&ScanStateRecord {
        platform: "windows".to_string(),
        last_successful_scan_at: "2026-08-08 11:00:00".to_string(),
        scanner_version: 2,
    })?;
    repository.upsert_scan_state(&ScanStateRecord {
        platform: "macos".to_string(),
        last_successful_scan_at: "2026-08-08 12:00:00".to_string(),
        scanner_version: 3,
    })?;

    let macos_state = repository
        .get_scan_state("macos")?
        .expect("macOS scan state should exist");
    let windows_state = repository
        .get_scan_state("windows")?
        .expect("Windows scan state should exist");

    assert_eq!(repository.count_scan_state()?, 2);
    assert_eq!(macos_state.last_successful_scan_at, "2026-08-08 12:00:00");
    assert_eq!(macos_state.scanner_version, 3);
    assert_eq!(windows_state.last_successful_scan_at, "2026-08-08 11:00:00");
    assert_eq!(repository.get_scan_state("linux")?, None);

    Ok(())
}

fn detected_application(id: &str) -> DetectedApplicationRecord {
    DetectedApplicationRecord {
        id: id.to_string(),
        application_id: None,
        identifier: Some(format!("com.example.{id}")),
        match_method: "unmatched".to_string(),
        name: id.replace('-', " "),
        path: format!("/Applications/{id}.app"),
        version: Some("1.0".to_string()),
        platform: "macos".to_string(),
        detected_at: test_timestamp(),
    }
}

fn application_metadata(
    id: &str,
    detected_application_id: &str,
    source_type: &str,
    metadata_key: &str,
    metadata_value: &str,
) -> ApplicationMetadataRecord {
    ApplicationMetadataRecord {
        id: id.to_string(),
        detected_application_id: detected_application_id.to_string(),
        source_type: source_type.to_string(),
        metadata_key: metadata_key.to_string(),
        metadata_value: metadata_value.to_string(),
        collected_at: test_timestamp(),
    }
}

fn documentation_source(
    id: &str,
    detected_application_id: &str,
    source_type: &str,
    source_reference: &str,
    title: Option<&str>,
) -> DocumentationSourceRecord {
    DocumentationSourceRecord {
        id: id.to_string(),
        detected_application_id: detected_application_id.to_string(),
        source_type: source_type.to_string(),
        source_reference: source_reference.to_string(),
        title: title.map(str::to_string),
        collected_at: test_timestamp(),
    }
}

fn document_chunk(
    id: &str,
    documentation_source_id: &str,
    detected_application_id: &str,
    chunk_index: i64,
    text: &str,
) -> DocumentChunkRecord {
    DocumentChunkRecord {
        id: id.to_string(),
        documentation_source_id: documentation_source_id.to_string(),
        detected_application_id: detected_application_id.to_string(),
        chunk_index,
        text: text.to_string(),
        text_hash: format!("hash-{id}"),
        parser_version: "test-parser-v1".to_string(),
        chunker_version: "test-chunker-v1".to_string(),
        created_at: test_timestamp(),
    }
}

fn capability_evidence(
    id: &str,
    detected_application_id: &str,
    capability_id: &str,
    source_type: &str,
    source_reference: &str,
    evidence_text: &str,
    confidence: f64,
    inference_method: &str,
) -> CapabilityEvidenceRecord {
    CapabilityEvidenceRecord {
        id: id.to_string(),
        detected_application_id: detected_application_id.to_string(),
        capability_id: capability_id.to_string(),
        source_type: source_type.to_string(),
        source_reference: source_reference.to_string(),
        evidence_text: evidence_text.to_string(),
        confidence,
        inference_method: inference_method.to_string(),
        collected_at: test_timestamp(),
    }
}

fn sqlite_object_exists(
    repository: &Repository,
    object_type: &str,
    object_name: &str,
) -> rusqlite::Result<bool> {
    let count: i64 = repository.connection.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = ?1 AND name = ?2",
        params![object_type, object_name],
        |row| row.get(0),
    )?;

    Ok(count == 1)
}

fn table_column_exists(
    repository: &Repository,
    table_name: &str,
    column_name: &str,
) -> rusqlite::Result<bool> {
    let sql = format!("PRAGMA table_info({table_name})");
    let mut statement = repository.connection.prepare(&sql)?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(columns.iter().any(|column| column == column_name))
}

fn schema_version(repository: &Repository) -> rusqlite::Result<i64> {
    repository.connection.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )
}

fn test_timestamp() -> String {
    "2026-08-07T12:00:00Z".to_string()
}
