// File overview: Matches detected local applications to curated catalog entries using stable identifiers and names.

use serde::Serialize;

use crate::database::models::ApplicationRecord;
use crate::platform::DiscoveredApplication;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ApplicationMatchMethod {
    Identifier,
    NormalizedName,
    Ambiguous,
    Unmatched,
}

impl ApplicationMatchMethod {
    pub fn as_storage_value(self) -> &'static str {
        match self {
            Self::Identifier => "identifier",
            Self::NormalizedName => "normalizedName",
            Self::Ambiguous => "ambiguous",
            Self::Unmatched => "unmatched",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedApplicationMatch {
    pub catalog_application: Option<ApplicationRecord>,
    pub discovered_application: DiscoveredApplication,
    pub match_method: ApplicationMatchMethod,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogApplication {
    pub identifier: Option<String>,
    pub record: ApplicationRecord,
}

impl CatalogApplication {
    pub fn new(record: ApplicationRecord) -> Self {
        let identifier = record.identifier.clone();

        Self { identifier, record }
    }

    #[cfg(test)]
    fn with_identifier(record: ApplicationRecord, identifier: impl Into<String>) -> Self {
        Self {
            identifier: Some(identifier.into()),
            record,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CatalogSelection<'a> {
    NoMatch,
    Unique(&'a CatalogApplication),
    Ambiguous,
}

pub fn match_discovered_applications(
    discovered_applications: Vec<DiscoveredApplication>,
    catalog_records: &[ApplicationRecord],
) -> Vec<DetectedApplicationMatch> {
    let catalog = catalog_records
        .iter()
        .cloned()
        .map(CatalogApplication::new)
        .collect::<Vec<_>>();

    discovered_applications
        .into_iter()
        .map(|discovered_application| {
            match_discovered_application(discovered_application, &catalog)
        })
        .collect()
}

pub fn match_discovered_application(
    discovered_application: DiscoveredApplication,
    catalog: &[CatalogApplication],
) -> DetectedApplicationMatch {
    if let Some(identifier) = discovered_application
        .identifier
        .as_deref()
        .and_then(normalize_identifier)
    {
        match find_identifier_match(&discovered_application, catalog, &identifier) {
            CatalogSelection::Unique(catalog_application) => {
                return matched(
                    discovered_application,
                    catalog_application,
                    ApplicationMatchMethod::Identifier,
                );
            }
            CatalogSelection::Ambiguous => {
                return without_catalog(discovered_application, ApplicationMatchMethod::Ambiguous);
            }
            CatalogSelection::NoMatch => {}
        }
    }

    let normalized_name = normalize_application_name(&discovered_application.name);

    match find_name_match(&discovered_application, catalog, &normalized_name) {
        CatalogSelection::Unique(catalog_application) => matched(
            discovered_application,
            catalog_application,
            ApplicationMatchMethod::NormalizedName,
        ),
        CatalogSelection::Ambiguous => {
            without_catalog(discovered_application, ApplicationMatchMethod::Ambiguous)
        }
        CatalogSelection::NoMatch => {
            without_catalog(discovered_application, ApplicationMatchMethod::Unmatched)
        }
    }
}

pub fn normalize_application_name(name: &str) -> String {
    let trimmed_name = name.trim();
    let name_without_bundle_suffix =
        strip_case_insensitive_suffix(trimmed_name, ".app").unwrap_or(trimmed_name);
    let mut normalized = String::new();
    let mut last_was_separator = true;

    for character in name_without_bundle_suffix.trim().chars() {
        if is_name_separator(character) {
            if !last_was_separator {
                normalized.push(' ');
                last_was_separator = true;
            }
            continue;
        }

        for lowercase_character in character.to_lowercase() {
            normalized.push(lowercase_character);
        }
        last_was_separator = false;
    }

    normalized.trim().to_string()
}

fn is_name_separator(character: char) -> bool {
    character.is_whitespace() || matches!(character, '-' | '_' | '.')
}

fn matched(
    discovered_application: DiscoveredApplication,
    catalog_application: &CatalogApplication,
    match_method: ApplicationMatchMethod,
) -> DetectedApplicationMatch {
    DetectedApplicationMatch {
        catalog_application: Some(catalog_application.record.clone()),
        discovered_application,
        match_method,
    }
}

fn without_catalog(
    discovered_application: DiscoveredApplication,
    match_method: ApplicationMatchMethod,
) -> DetectedApplicationMatch {
    DetectedApplicationMatch {
        catalog_application: None,
        discovered_application,
        match_method,
    }
}

fn find_identifier_match<'a>(
    discovered_application: &DiscoveredApplication,
    catalog: &'a [CatalogApplication],
    normalized_identifier: &str,
) -> CatalogSelection<'a> {
    select_best_catalog_match(
        discovered_application,
        catalog
            .iter()
            .filter(|catalog_application| {
                catalog_application
                    .identifier
                    .as_deref()
                    .and_then(normalize_identifier)
                    .as_deref()
                    == Some(normalized_identifier)
            })
            .collect(),
    )
}

fn find_name_match<'a>(
    discovered_application: &DiscoveredApplication,
    catalog: &'a [CatalogApplication],
    normalized_name: &str,
) -> CatalogSelection<'a> {
    select_best_catalog_match(
        discovered_application,
        catalog
            .iter()
            .filter(|catalog_application| {
                normalize_application_name(&catalog_application.record.name) == normalized_name
            })
            .collect(),
    )
}

fn select_best_catalog_match<'a>(
    discovered_application: &DiscoveredApplication,
    candidates: Vec<&'a CatalogApplication>,
) -> CatalogSelection<'a> {
    let mut compatible_candidates = candidates
        .into_iter()
        .filter(|catalog_application| {
            platform_matches(
                &discovered_application.platform,
                &catalog_application.record.platform,
            )
        })
        .collect::<Vec<_>>();

    compatible_candidates.sort_by_key(|catalog_application| {
        platform_match_rank(
            &discovered_application.platform,
            &catalog_application.record.platform,
        )
    });

    let Some(best_rank) = compatible_candidates.first().map(|catalog_application| {
        platform_match_rank(
            &discovered_application.platform,
            &catalog_application.record.platform,
        )
    }) else {
        return CatalogSelection::NoMatch;
    };

    let best_candidates = compatible_candidates
        .into_iter()
        .filter(|catalog_application| {
            platform_match_rank(
                &discovered_application.platform,
                &catalog_application.record.platform,
            ) == best_rank
        })
        .collect::<Vec<_>>();

    match best_candidates.as_slice() {
        [] => CatalogSelection::NoMatch,
        [catalog_application] => CatalogSelection::Unique(catalog_application),
        _ => CatalogSelection::Ambiguous,
    }
}

fn platform_matches(discovered_platform: &str, catalog_platform: &str) -> bool {
    discovered_platform == catalog_platform || catalog_platform == "cross-platform"
}

fn platform_match_rank(discovered_platform: &str, catalog_platform: &str) -> u8 {
    if discovered_platform == catalog_platform {
        0
    } else {
        1
    }
}

fn normalize_identifier(identifier: &str) -> Option<String> {
    let normalized = identifier.trim().to_ascii_lowercase();

    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn strip_case_insensitive_suffix<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    let suffix_start = value.len().checked_sub(suffix.len())?;
    let value_suffix = value.get(suffix_start..)?;

    if value_suffix.eq_ignore_ascii_case(suffix) {
        value.get(..suffix_start)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::database::{seed_initial_data, Repository};
    use crate::platform::{LaunchTarget, MacOsPlatformAdapter, PlatformAdapter};

    use super::*;

    #[test]
    fn normalizes_names_for_safe_exact_comparison() {
        assert_eq!(
            normalize_application_name("  Google Chrome  "),
            "google chrome"
        );
        assert_eq!(normalize_application_name("google chrome"), "google chrome");
        assert_eq!(
            normalize_application_name("Microsoft-PowerToys"),
            "microsoft powertoys"
        );
        assert_eq!(
            normalize_application_name("Microsoft   PowerToys.app"),
            "microsoft powertoys"
        );
    }

    #[test]
    fn unicode_names_do_not_panic_when_stripping_bundle_suffix() {
        assert_eq!(normalize_application_name("猫"), "猫");
        assert_eq!(normalize_application_name("абв"), "абв");
        assert_eq!(
            normalize_application_name("  Фотографія.APP  "),
            "фотографія"
        );
        assert_eq!(normalize_application_name("Кіт.app"), "кіт");
    }

    #[test]
    fn normalization_preserves_meaningful_punctuation_to_avoid_collisions() {
        assert_eq!(normalize_application_name("C++"), "c++");
        assert_eq!(normalize_application_name("C"), "c");
        assert_ne!(
            normalize_application_name("C++"),
            normalize_application_name("C")
        );
        assert_ne!(
            normalize_application_name("A+B"),
            normalize_application_name("AB")
        );
    }

    #[test]
    fn punctuation_collision_does_not_match_different_application_name() {
        let discovered_application = discovered_application("C", None, "macos");
        let catalog = vec![CatalogApplication::new(catalog_application(
            "cplusplus",
            "C++",
            "cross-platform",
        ))];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::Unmatched);
        assert!(result.catalog_application.is_none());
    }

    #[test]
    fn identifier_match_takes_priority_over_name_match() {
        let discovered_application =
            discovered_application("Preview", Some("com.example.real"), "macos");
        let catalog = vec![
            CatalogApplication::with_identifier(
                catalog_application("catalog-by-name", "Preview", "macos"),
                "com.example.other",
            ),
            CatalogApplication::with_identifier(
                catalog_application("catalog-by-identifier", "Different Name", "macos"),
                "com.example.real",
            ),
        ];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::Identifier);
        assert_eq!(
            result
                .catalog_application
                .as_ref()
                .map(|application| application.id.as_str()),
            Some("catalog-by-identifier")
        );
    }

    #[test]
    fn sqlite_seed_catalog_identifier_matches_before_name_fallback() {
        let repository = Repository::open_in_memory().expect("in-memory repository should open");
        seed_initial_data(&repository).expect("seed data should load");
        let catalog = repository
            .list_applications()
            .expect("catalog applications should read");
        let discovered_application =
            discovered_application("Not Preview", Some("com.apple.Preview"), "macos");

        let result = match_discovered_applications(vec![discovered_application], &catalog)
            .into_iter()
            .next()
            .expect("one match result should be returned");

        assert_eq!(result.match_method, ApplicationMatchMethod::Identifier);
        assert_eq!(
            result
                .catalog_application
                .as_ref()
                .map(|application| application.id.as_str()),
            Some("macos-preview")
        );
    }

    #[test]
    fn exact_platform_candidate_wins_over_cross_platform_candidate() {
        let discovered_application = discovered_application("Example Tool", None, "macos");
        let catalog = vec![
            CatalogApplication::new(catalog_application(
                "cross-platform-example-tool",
                "Example Tool",
                "cross-platform",
            )),
            CatalogApplication::new(catalog_application(
                "macos-example-tool",
                "Example Tool",
                "macos",
            )),
        ];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::NormalizedName);
        assert_eq!(
            result
                .catalog_application
                .as_ref()
                .map(|application| application.id.as_str()),
            Some("macos-example-tool")
        );
    }

    #[test]
    fn ambiguous_name_candidates_do_not_select_by_catalog_id() {
        let discovered_application = discovered_application("Preview", None, "macos");
        let catalog = vec![
            CatalogApplication::new(catalog_application("aaa-preview", "Preview", "macos")),
            CatalogApplication::new(catalog_application("zzz-preview", "Preview", "macos")),
        ];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::Ambiguous);
        assert!(result.catalog_application.is_none());
    }

    #[test]
    fn ambiguous_identifier_candidates_do_not_fall_back_to_name_match() {
        let discovered_application =
            discovered_application("Preview", Some("com.example.preview"), "macos");
        let catalog = vec![
            CatalogApplication::with_identifier(
                catalog_application("aaa-preview", "Preview", "macos"),
                "com.example.preview",
            ),
            CatalogApplication::with_identifier(
                catalog_application("zzz-preview", "Another Preview", "macos"),
                "com.example.preview",
            ),
        ];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::Ambiguous);
        assert!(result.catalog_application.is_none());
    }

    #[test]
    fn normalized_name_match_works_when_identifier_is_unavailable() {
        let discovered_application =
            discovered_application("  quicktime-player.app ", None, "macos");
        let catalog = vec![CatalogApplication::new(catalog_application(
            "macos-quicktime-player",
            "QuickTime Player",
            "macos",
        ))];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::NormalizedName);
        assert_eq!(
            result
                .catalog_application
                .as_ref()
                .map(|application| application.id.as_str()),
            Some("macos-quicktime-player")
        );
    }

    #[test]
    fn unknown_application_stays_unmatched() {
        let discovered_application = discovered_application("Unknown Tool", None, "macos");
        let catalog = vec![CatalogApplication::new(catalog_application(
            "macos-preview",
            "Preview",
            "macos",
        ))];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::Unmatched);
        assert!(result.catalog_application.is_none());
    }

    #[test]
    fn similar_names_do_not_match_by_substring() {
        let discovered_application = discovered_application("Visual Studio", None, "macos");
        let catalog = vec![CatalogApplication::new(catalog_application(
            "visual-studio-code",
            "Visual Studio Code",
            "cross-platform",
        ))];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::Unmatched);
        assert!(result.catalog_application.is_none());
    }

    #[test]
    fn original_discovered_data_is_preserved() {
        let original_path = PathBuf::from("/Applications/Original Name.app");
        let discovered_application = DiscoveredApplication {
            catalog_application_id: None,
            identifier: None,
            launch_target: LaunchTarget::ApplicationPath(original_path.clone()),
            name: "  Original Name.app  ".to_string(),
            path: original_path.clone(),
            platform: "macos".to_string(),
            version: Some("1.0".to_string()),
        };
        let catalog = vec![CatalogApplication::new(catalog_application(
            "original-name",
            "Original Name",
            "macos",
        ))];

        let result = match_discovered_application(discovered_application, &catalog);

        assert_eq!(result.match_method, ApplicationMatchMethod::NormalizedName);
        assert_eq!(result.discovered_application.name, "  Original Name.app  ");
        assert_eq!(result.discovered_application.path, original_path);
        assert_eq!(
            result.discovered_application.version.as_deref(),
            Some("1.0")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_scan_matches_seed_catalog_without_persistence() {
        let repository = Repository::open_in_memory().expect("in-memory repository should open");
        seed_initial_data(&repository).expect("seed data should load");

        let catalog = repository
            .list_applications()
            .expect("catalog applications should read");
        let discovered_applications = MacOsPlatformAdapter
            .discover_applications()
            .expect("macOS application scan should complete");
        let matches = match_discovered_applications(discovered_applications, &catalog);
        let matched_count = matches
            .iter()
            .filter(|application_match| application_match.catalog_application.is_some())
            .count();

        eprintln!(
            "application matcher matched {} of {} scanned applications",
            matched_count,
            matches.len()
        );
        eprintln!(
            "matched samples: {}",
            sample_matched_applications(&matches).join(", ")
        );
        eprintln!(
            "unmatched samples: {}",
            sample_unmatched_applications(&matches).join(", ")
        );
        eprintln!("match methods: {}", match_method_summary(&matches));

        assert!(!matches.is_empty());
        assert!(matched_count > 0);
    }

    fn catalog_application(id: &str, name: &str, platform: &str) -> ApplicationRecord {
        ApplicationRecord {
            id: id.to_string(),
            identifier: None,
            name: name.to_string(),
            platform: platform.to_string(),
            is_system: true,
            is_free: true,
            is_local: true,
        }
    }

    fn discovered_application(
        name: &str,
        identifier: Option<&str>,
        platform: &str,
    ) -> DiscoveredApplication {
        let path = PathBuf::from(format!("/Applications/{name}.app"));

        DiscoveredApplication {
            catalog_application_id: None,
            identifier: identifier.map(str::to_string),
            launch_target: LaunchTarget::ApplicationPath(path.clone()),
            name: name.to_string(),
            path,
            platform: platform.to_string(),
            version: None,
        }
    }

    fn sample_matched_applications(matches: &[DetectedApplicationMatch]) -> Vec<String> {
        matches
            .iter()
            .filter_map(|application_match| {
                application_match
                    .catalog_application
                    .as_ref()
                    .map(|catalog_application| {
                        format!(
                            "{} -> {} ({:?})",
                            application_match.discovered_application.name,
                            catalog_application.name,
                            application_match.match_method
                        )
                    })
            })
            .take(5)
            .collect()
    }

    fn sample_unmatched_applications(matches: &[DetectedApplicationMatch]) -> Vec<String> {
        matches
            .iter()
            .filter(|application_match| application_match.catalog_application.is_none())
            .map(|application_match| application_match.discovered_application.name.clone())
            .take(5)
            .collect()
    }

    fn match_method_summary(matches: &[DetectedApplicationMatch]) -> String {
        let identifier = count_matches_by_method(matches, ApplicationMatchMethod::Identifier);
        let normalized_name =
            count_matches_by_method(matches, ApplicationMatchMethod::NormalizedName);
        let ambiguous = count_matches_by_method(matches, ApplicationMatchMethod::Ambiguous);
        let unmatched = count_matches_by_method(matches, ApplicationMatchMethod::Unmatched);

        format!(
            "identifier={identifier}, normalizedName={normalized_name}, ambiguous={ambiguous}, unmatched={unmatched}"
        )
    }

    fn count_matches_by_method(
        matches: &[DetectedApplicationMatch],
        method: ApplicationMatchMethod,
    ) -> usize {
        matches
            .iter()
            .filter(|application_match| application_match.match_method == method)
            .count()
    }
}
