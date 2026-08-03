use serde::Serialize;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OsInfo {
    platform: String,
    architecture: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Application {
    id: String,
    name: String,
    executable: Option<String>,
    installed: bool,
    system_tool: bool,
    free: bool,
    local: bool,
    requires_internet: bool,
    platform: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    id: String,
    application: Application,
    capability: String,
    score: f64,
    explanation: String,
    instruction_steps: Vec<String>,
}

#[cfg(debug_assertions)]
fn log_command(command_name: &str) {
    eprintln!("[ipc] {command_name} command invoked");
}

#[cfg(not(debug_assertions))]
fn log_command(_command_name: &str) {}

fn mock_applications() -> Vec<Application> {
    vec![
        Application {
            id: "preview".to_string(),
            name: "Preview".to_string(),
            executable: Some("/System/Applications/Preview.app".to_string()),
            installed: true,
            system_tool: true,
            free: true,
            local: true,
            requires_internet: false,
            platform: "macos".to_string(),
        },
        Application {
            id: "quicktime-player".to_string(),
            name: "QuickTime Player".to_string(),
            executable: Some("/System/Applications/QuickTime Player.app".to_string()),
            installed: true,
            system_tool: true,
            free: true,
            local: true,
            requires_internet: false,
            platform: "macos".to_string(),
        },
        Application {
            id: "finder".to_string(),
            name: "Finder".to_string(),
            executable: Some("/System/Library/CoreServices/Finder.app".to_string()),
            installed: true,
            system_tool: true,
            free: true,
            local: true,
            requires_internet: false,
            platform: "macos".to_string(),
        },
    ]
}

#[tauri::command]
pub fn get_os_info() -> OsInfo {
    log_command("get_os_info");

    OsInfo {
        platform: std::env::consts::OS.to_string(),
        architecture: std::env::consts::ARCH.to_string(),
    }
}

#[tauri::command]
pub fn get_mock_applications() -> Vec<Application> {
    log_command("get_mock_applications");

    mock_applications()
}

#[tauri::command]
pub fn get_mock_recommendations() -> Vec<Recommendation> {
    log_command("get_mock_recommendations");

    let applications = mock_applications();
    let preview = applications[0].clone();
    let quicktime = applications[1].clone();
    let finder = applications[2].clone();

    vec![
        Recommendation {
            id: "preview-pdf-merge".to_string(),
            application: preview,
            capability: "pdf.merge".to_string(),
            score: 0.94,
            explanation:
                "Preview is already installed, works locally, and can combine PDF pages without extra software."
                    .to_string(),
            instruction_steps: vec![
                "Open the PDF files in Preview.".to_string(),
                "Show thumbnails from the sidebar.".to_string(),
                "Drag pages between documents, then save the combined file.".to_string(),
            ],
        },
        Recommendation {
            id: "quicktime-screen-record".to_string(),
            application: quicktime,
            capability: "screen.record".to_string(),
            score: 0.88,
            explanation:
                "QuickTime Player is local, free, and supports simple screen recording on macOS."
                    .to_string(),
            instruction_steps: vec![
                "Open QuickTime Player.".to_string(),
                "Choose File, then New Screen Recording.".to_string(),
                "Select the recording area and start recording.".to_string(),
            ],
        },
        Recommendation {
            id: "finder-archive".to_string(),
            application: finder,
            capability: "files.archive".to_string(),
            score: 0.82,
            explanation: "Finder is a built-in local option for creating archives from selected files."
                .to_string(),
            instruction_steps: vec![
                "Select the files in Finder.".to_string(),
                "Open the context menu.".to_string(),
                "Choose Compress to create a zip archive.".to_string(),
            ],
        },
    ]
}
