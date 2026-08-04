mod commands;
mod database;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let database_path = database::database_path(app.handle())?;
            let repository = database::initialize_database(&database_path)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::Other, error))?;

            #[cfg(debug_assertions)]
            {
                database::cleanup_development_smoke_records(&repository)
                    .map_err(|error| std::io::Error::new(std::io::ErrorKind::Other, error))?;

                let smoke_check = database::run_development_smoke_check()
                    .map_err(|error| std::io::Error::new(std::io::ErrorKind::Other, error))?;

                eprintln!(
                    "[db] SQLite database initialized at {}; in-memory smoke check passed ({} capabilities, {} applications)",
                    database_path.display(),
                    smoke_check.capabilities_count,
                    smoke_check.applications_count
                );
            }

            drop(repository);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_os_info,
            commands::get_mock_applications,
            commands::get_mock_recommendations
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
