// File overview: Wires the Rust backend modules and exposes Tauri commands for the desktop application.

mod application_capability_resolution;
mod application_evidence_collection;
mod application_matching;
mod automator_catalog;
mod candidate_resolution;
mod capability_discovery;
#[cfg(test)]
#[path = "../tests/evaluation/capability_discovery_real_smoke.rs"]
mod capability_discovery_real_smoke;
mod commands;
mod database;
mod detected_application_sync;
mod device_analysis;
mod device_knowledge;
mod document_knowledge;
#[cfg(test)]
#[path = "../tests/evaluation/evaluation_methodology.rs"]
mod evaluation_methodology;
mod hybrid_retrieval;
#[cfg(test)]
#[path = "../tests/evaluation/hybrid_retrieval_recall.rs"]
mod hybrid_retrieval_recall;
#[cfg(test)]
#[path = "../tests/evaluation/intent_engine_comparison.rs"]
mod intent_engine_comparison;
#[cfg(test)]
#[path = "../tests/evaluation/intent_evaluation_dataset.rs"]
mod intent_evaluation_dataset;
pub mod keyword_intent_engine;
#[cfg(test)]
#[path = "../tests/evaluation/legacy_closed_set_intent.rs"]
mod legacy_closed_set_intent;
mod local_ai;
pub mod platform;
pub mod query_normalization;
mod recommendation_explanation;
mod recommendation_pipeline;
mod recommendation_ranking;
mod scan_diagnostics;
mod vector_math;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let database_path = database::database_path(app.handle())?;
            let repository = database::initialize_database(&database_path)
                .map_err(std::io::Error::other)?;

            #[cfg(debug_assertions)]
            database::cleanup_development_smoke_records(&repository)
                .map_err(std::io::Error::other)?;

            let seed_summary = database::seed_initial_data(&repository)
                .map_err(std::io::Error::other)?;

            #[cfg(not(debug_assertions))]
            drop(seed_summary);

            let metadata_backfill_summary =
                application_evidence_collection::backfill_missing_application_metadata(
                    &repository,
                )
                .map_err(std::io::Error::other)?;

            #[cfg(debug_assertions)]
            if metadata_backfill_summary.inspected_applications > 0 {
                eprintln!(
                    "[db] backfilled application metadata for {} applications that predated the Tier-0 collector ({} metadata records, {} documentation sources)",
                    metadata_backfill_summary.inspected_applications,
                    metadata_backfill_summary.metadata_records,
                    metadata_backfill_summary.documentation_sources
                );
            }

            let automator_catalog_summary =
                automator_catalog::refresh_automator_catalog(&repository)
                    .map_err(std::io::Error::other)?;

            #[cfg(debug_assertions)]
            if automator_catalog_summary.actions_collected > 0 {
                eprintln!(
                    "[db] refreshed OS-derived Automator catalog: {} actions ({} name a concrete application, {} name only \"System\", {} unattributed; {} distinct UTI types; {} localized to {:?})",
                    automator_catalog_summary.actions_collected,
                    automator_catalog_summary.concrete_application_count,
                    automator_catalog_summary.system_only_application_count,
                    automator_catalog_summary.unattributed_application_count,
                    automator_catalog_summary.distinct_uti_type_count,
                    automator_catalog_summary.localized_action_count,
                    automator_catalog_summary.resolved_locale
                );
            }

            let document_index_backfill_summary =
                document_knowledge::backfill_missing_document_index(&repository)
                    .map_err(std::io::Error::other)?;

            #[cfg(debug_assertions)]
            if document_index_backfill_summary.sources_indexed > 0 {
                eprintln!(
                    "[db] backfilled document index for {} documentation sources that predated scan-time chunking ({} document chunks)",
                    document_index_backfill_summary.sources_indexed,
                    document_index_backfill_summary.chunks_total
                );
            }

            #[cfg(debug_assertions)]
            {
                let smoke_check = database::run_development_smoke_check()
                    .map_err(std::io::Error::other)?;

                eprintln!(
                    "[db] SQLite database initialized at {}; seeded {} capabilities, {} applications, {} mappings; in-memory smoke check passed ({} capabilities, {} applications)",
                    database_path.display(),
                    seed_summary.capabilities_count,
                    seed_summary.applications_count,
                    seed_summary.application_capabilities_count,
                    smoke_check.capabilities_count,
                    smoke_check.applications_count
                );
            }

            drop(repository);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_os_info,
            commands::get_detected_applications,
            commands::get_scan_diagnostics,
            commands::ensure_device_analysis,
            commands::force_device_analysis_rescan,
            commands::resolve_recommendation_candidates,
            commands::rank_recommendations_for_capability,
            commands::get_recommendations_for_query,
            commands::get_local_model_runtime_status,
            commands::select_local_intent_model,
            commands::pull_local_intent_model,
            commands::pull_local_embedding_model,
            commands::analyze_dynamic_capabilities,
            commands::stop_local_ai_enrichment
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
