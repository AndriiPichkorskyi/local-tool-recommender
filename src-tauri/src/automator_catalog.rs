// File overview: Persists the OS-derived Automator action catalog (see
// docs/os-derived-capability-catalog.md §5) -- capabilities the OS declares
// itself, refreshed as a full replace on every scan since Automator actions
// are OS-owned rather than user data to merge.

use crate::database::models::{
    AutomatorCapabilityRecord, CapabilityExampleRecord, CapabilityIoDirection, CapabilityIoRecord,
    CapabilityLocalizationRecord,
};
use crate::database::{DatabaseResult, Repository};
use crate::platform::macos_automator::{
    current_os_locale, AutomatorAction, MacOsAutomatorActionCollector,
};
use crate::platform::{current_platform_kind, PlatformKind, ScanWarningSummary};

const AUTOMATOR_ORIGIN: &str = "automator";
const ENGLISH_LOCALE_PREFIX: &str = "en";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AutomatorCatalogRefreshSummary {
    pub actions_collected: usize,
    pub system_only_application_count: usize,
    pub concrete_application_count: usize,
    pub unattributed_application_count: usize,
    pub localized_action_count: usize,
    pub distinct_uti_type_count: usize,
    pub resolved_locale: Option<String>,
    pub warnings: ScanWarningSummary,
}

/// Collects the current machine's Automator catalog and replaces every
/// `origin = 'automator'` capability with it. Only macOS has Automator; on
/// other platforms this is a no-op that persists nothing.
pub fn refresh_automator_catalog(
    repository: &Repository,
) -> DatabaseResult<AutomatorCatalogRefreshSummary> {
    if current_platform_kind() != PlatformKind::Macos {
        return Ok(AutomatorCatalogRefreshSummary::default());
    }

    let additional_locale = additional_locale_to_collect(current_os_locale());
    let report = MacOsAutomatorActionCollector.collect_all(additional_locale.as_deref());
    let summary = summarize(
        &report.actions,
        additional_locale.as_deref(),
        &report.warnings,
    );

    persist_actions(repository, &report.actions)?;

    Ok(summary)
}

/// English is already the canonical `capabilities.name`/`description`, so
/// collecting it again as an "additional" locale would only produce
/// duplicate rows. Per the amendment to §5.1: only English (canonical) plus
/// whatever locale the OS reports are collected -- never a fixed language
/// list -- so this is the one place that decision is applied.
fn additional_locale_to_collect(os_locale: Option<String>) -> Option<String> {
    os_locale.filter(|locale| {
        !locale
            .split(['_', '-'])
            .next()
            .is_some_and(|primary| primary.eq_ignore_ascii_case(ENGLISH_LOCALE_PREFIX))
    })
}

fn persist_actions(repository: &Repository, actions: &[AutomatorAction]) -> DatabaseResult<()> {
    repository.begin_immediate_transaction()?;

    let result = (|| -> DatabaseResult<()> {
        repository.delete_capabilities_by_origin(AUTOMATOR_ORIGIN)?;

        for action in actions {
            persist_action(repository, action)?;
        }

        Ok(())
    })();

    match result {
        Ok(()) => {
            repository.commit_transaction()?;
            Ok(())
        }
        Err(error) => {
            repository.rollback_transaction()?;
            Err(error)
        }
    }
}

fn persist_action(repository: &Repository, action: &AutomatorAction) -> DatabaseResult<()> {
    let capability_id = capability_id_for_bundle(&action.bundle_path);

    repository.upsert_automator_capability(&AutomatorCapabilityRecord {
        id: capability_id.clone(),
        name: action.name.clone(),
        description: action.description.clone(),
        source_application: joined_application(&action.application),
        category: action.category.clone(),
    })?;

    for uti_type in &action.accepts_types {
        repository.upsert_capability_io(&CapabilityIoRecord {
            capability_id: capability_id.clone(),
            direction: CapabilityIoDirection::Accepts,
            uti_type: uti_type.clone(),
        })?;
    }

    for uti_type in &action.provides_types {
        repository.upsert_capability_io(&CapabilityIoRecord {
            capability_id: capability_id.clone(),
            direction: CapabilityIoDirection::Provides,
            uti_type: uti_type.clone(),
        })?;
    }

    for keyword in &action.keywords {
        repository.upsert_capability_example(&CapabilityExampleRecord {
            id: stable_record_id("automator-example", &[&capability_id, "en", keyword]),
            capability_id: capability_id.clone(),
            text: keyword.clone(),
            language: "en".to_string(),
        })?;
    }

    let Some(localized) = &action.localized else {
        return Ok(());
    };

    if localized.name.is_some() || localized.description.is_some() {
        repository.upsert_capability_localization(&CapabilityLocalizationRecord {
            capability_id: capability_id.clone(),
            locale: localized.locale.clone(),
            name: localized
                .name
                .clone()
                .unwrap_or_else(|| action.name.clone()),
            description: localized
                .description
                .clone()
                .unwrap_or_else(|| action.description.clone()),
        })?;
    }

    for keyword in &localized.keywords {
        repository.upsert_capability_example(&CapabilityExampleRecord {
            id: stable_record_id(
                "automator-example",
                &[&capability_id, &localized.locale, keyword],
            ),
            capability_id: capability_id.clone(),
            text: keyword.clone(),
            language: localized.locale.clone(),
        })?;
    }

    Ok(())
}

fn joined_application(application: &[String]) -> Option<String> {
    if application.is_empty() {
        None
    } else {
        Some(application.join(", "))
    }
}

fn summarize(
    actions: &[AutomatorAction],
    resolved_locale: Option<&str>,
    warnings: &ScanWarningSummary,
) -> AutomatorCatalogRefreshSummary {
    let mut summary = AutomatorCatalogRefreshSummary {
        actions_collected: actions.len(),
        resolved_locale: resolved_locale.map(str::to_string),
        warnings: warnings.clone(),
        ..AutomatorCatalogRefreshSummary::default()
    };
    let mut distinct_uti_types = std::collections::HashSet::new();

    for action in actions {
        if action.application.is_empty() {
            summary.unattributed_application_count += 1;
        } else if action
            .application
            .iter()
            .any(|application| application != "System")
        {
            summary.concrete_application_count += 1;
        } else {
            summary.system_only_application_count += 1;
        }

        if action.localized.is_some() {
            summary.localized_action_count += 1;
        }

        distinct_uti_types.extend(action.accepts_types.iter().map(String::as_str));
        distinct_uti_types.extend(action.provides_types.iter().map(String::as_str));
    }

    summary.distinct_uti_type_count = distinct_uti_types.len();

    summary
}

fn capability_id_for_bundle(bundle_path: &std::path::Path) -> String {
    stable_record_id("automator", &[&bundle_path.to_string_lossy()])
}

fn stable_record_id(prefix: &str, parts: &[&str]) -> String {
    let mut bytes = Vec::new();

    for part in parts {
        bytes.extend_from_slice(part.as_bytes());
        bytes.push(0);
    }

    format!("{prefix}:{}", hex_encode(&bytes))
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::macos_automator::AutomatorLocalizedText;

    fn action(bundle_path: &str) -> AutomatorAction {
        AutomatorAction {
            bundle_path: std::path::PathBuf::from(bundle_path),
            name: "Take Screenshot".to_string(),
            description: "This action takes a screenshot of your computer.".to_string(),
            application: vec!["System".to_string()],
            category: Some("AMCategoryUtilities".to_string()),
            keywords: vec!["Image".to_string(), "Photo".to_string()],
            accepts_types: vec!["public.image".to_string()],
            provides_types: vec!["public.image".to_string()],
            localized: None,
        }
    }

    #[test]
    fn additional_locale_skips_english_variants() {
        assert_eq!(
            additional_locale_to_collect(Some("en_US".to_string())),
            None
        );
        assert_eq!(additional_locale_to_collect(Some("en".to_string())), None);
        assert_eq!(
            additional_locale_to_collect(Some("uk_UA".to_string())),
            Some("uk_UA".to_string())
        );
        assert_eq!(additional_locale_to_collect(None), None);
    }

    #[test]
    fn refresh_persists_capability_io_and_examples_for_a_collected_action() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let mut collected = action("/System/Library/Automator/Take Screenshot.action");
        collected.localized = Some(AutomatorLocalizedText {
            locale: "uk".to_string(),
            name: Some("Зробити знімок екрана".to_string()),
            description: Some("Ця дія створює знімок екрана.".to_string()),
            keywords: vec!["Зображення".to_string()],
        });

        persist_actions(&repository, std::slice::from_ref(&collected))?;

        let capability_id = capability_id_for_bundle(&collected.bundle_path);
        let capabilities = repository.list_capability_details()?;
        let capability = capabilities
            .iter()
            .find(|capability| capability.id == capability_id)
            .expect("action should be persisted as a capability");

        assert_eq!(capability.origin, "automator");
        assert_eq!(capability.name, "Take Screenshot");

        let io = repository.list_capability_io(&capability_id)?;
        assert_eq!(io.len(), 2);

        let localizations = repository.list_capability_localizations(&capability_id)?;
        assert_eq!(localizations.len(), 1);
        assert_eq!(localizations[0].locale, "uk");

        assert_eq!(repository.count_capability_examples_by_language("en")?, 2);
        assert_eq!(repository.count_capability_examples_by_language("uk")?, 1);

        Ok(())
    }

    #[test]
    fn refresh_is_a_full_replace_removing_actions_no_longer_present() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let first = action("/System/Library/Automator/Take Screenshot.action");
        let second = action("/System/Library/Automator/Split PDF.action");

        persist_actions(&repository, &[first.clone(), second])?;
        assert_eq!(repository.count_capabilities_by_origin("automator")?, 2);

        persist_actions(&repository, std::slice::from_ref(&first))?;

        assert_eq!(repository.count_capabilities_by_origin("automator")?, 1);
        let capability_id = capability_id_for_bundle(&first.bundle_path);
        let capabilities = repository.list_capability_details()?;
        assert!(capabilities
            .iter()
            .any(|capability| capability.id == capability_id));

        Ok(())
    }

    #[test]
    fn summarize_counts_system_only_versus_concrete_application() {
        let system_only = action("/a.action");
        let mut concrete = action("/b.action");
        concrete.application = vec!["Preview".to_string()];
        let mut mixed = action("/c.action");
        mixed.application = vec!["System".to_string(), "TextEdit".to_string()];
        let mut unattributed = action("/d.action");
        unattributed.application = Vec::new();

        let actions = vec![system_only, concrete, mixed, unattributed];
        let warnings = ScanWarningSummary::default();
        let summary = summarize(&actions, Some("uk"), &warnings);

        assert_eq!(summary.actions_collected, 4);
        assert_eq!(summary.system_only_application_count, 1);
        assert_eq!(summary.concrete_application_count, 2);
        assert_eq!(summary.unattributed_application_count, 1);
        assert_eq!(summary.distinct_uti_type_count, 1);
    }

    /// Runs the real collector against this machine's actual `.action`
    /// bundles and writes the result into the same on-disk database the
    /// packaged app uses, so the catalog can be inspected with `sqlite3`
    /// directly (see `docs/os-derived-capability-catalog.md` §5). Ignored by
    /// default since it mutates real application state; run explicitly with
    /// `cargo test --lib automator_catalog::tests::real_macos_automator_catalog_refresh_writes_to_the_application_database -- --ignored --nocapture`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "writes to the real on-disk application database"]
    fn real_macos_automator_catalog_refresh_writes_to_the_application_database() {
        let home = std::env::var("HOME").expect("HOME should be set");
        let database_path = std::path::PathBuf::from(home)
            .join("Library/Application Support/com.andriipichkorskyi.tauri-app")
            .join("local-tool-recommender.sqlite3");

        let repository = crate::database::initialize_database(&database_path)
            .expect("real application database should open");
        let summary = refresh_automator_catalog(&repository)
            .expect("refresh against the real machine's Automator catalog should succeed");

        eprintln!("{summary:#?}");

        assert!(summary.actions_collected > 0);
    }
}
