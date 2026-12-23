//! TermX de escritorio. Esta capa solo compone: la lógica vive en los crates
//! (`termx-session`, `termx-ssh`, `termx-sftp`, `termx-vault`, `termx-profiles`…) y se prueba sin ventana.

mod commands;
mod edition;
mod state;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("TERMX_LOG").unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(commands::updates::Pending::default())
        .setup(|app| {
            let location = edition::data_location(
                std::env::var_os("TERMX_DATA_DIR").map(Into::into),
                std::env::current_exe().ok(),
                std::env::var_os("APPIMAGE").map(Into::into),
                || app.path().app_data_dir().ok(),
            )?;
            let dir = location.dir.clone();
            std::fs::create_dir_all(&dir)?;
            // La ventana se crea aquí (`create: false` en tauri.conf.json) para que, en modo
            // portable, los datos del webview (WebView2/WebKitGTK) también queden en la carpeta.
            for config in &app.config().app.windows {
                let mut window = tauri::WebviewWindowBuilder::from_config(app.handle(), config)?;
                if location.portable {
                    window = window.data_directory(dir.join("webview"));
                }
                window.build()?;
            }
            app.manage(location);
            app.manage(state::AppState::new(&dir));
            commands::ai::init_engine(app.handle());
            commands::ai::restore(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            edition::app_edition,
            commands::session::open_session,
            commands::session::local_shells,
            commands::session::write_session,
            commands::session::resize_session,
            commands::session::ack_session,
            commands::session::close_session,
            commands::session::session_log,
            commands::sftp::local_home,
            commands::sftp::local_list,
            commands::session::session_set_vendor,
            commands::logging::logging_get,
            commands::logging::logging_set,
            commands::logging::logging_preview,
            commands::highlight::highlight_get,
            commands::highlight::highlight_set_enabled,
            commands::highlight::highlight_toggle_rule,
            commands::highlight::highlight_save_rule,
            commands::highlight::highlight_delete_rule,
            commands::highlight::highlight_check_pattern,
            commands::history::history_list,
            commands::history::history_add,
            commands::history::history_remove,
            commands::history::history_clear,
            commands::history::history_remote,
            commands::multiexec::multi_exec_check,
            commands::multiexec::multi_exec_send,
            commands::host_key::answer_host_key,
            commands::auth_prompt::answer_auth,
            commands::auth_prompt::agent_keys,
            commands::known_hosts::known_hosts_list,
            commands::known_hosts::known_hosts_remove,
            commands::vault::vault_status,
            commands::vault::vault_create,
            commands::vault::vault_unlock,
            commands::vault::vault_lock,
            commands::vault::vault_list,
            commands::vault::vault_add,
            commands::vault::vault_rename,
            commands::vault::vault_delete,
            commands::vault::vault_public_key,
            commands::vault::vault_set_certificate,
            commands::vault::vault_change_master,
            commands::profiles::profiles_list,
            commands::profiles::profile_add,
            commands::profiles::profile_update,
            commands::profiles::profile_move,
            commands::profiles::profile_delete,
            commands::profiles::profile_duplicate,
            commands::profiles::profile_resolve,
            commands::profiles::profiles_search,
            commands::tunnels::tunnels_list,
            commands::tunnels::tunnel_add,
            commands::tunnels::tunnel_remove,
            commands::sftp::sftp_home,
            commands::sftp::sftp_list,
            commands::sftp::sftp_mkdir,
            commands::sftp::sftp_rename,
            commands::sftp::sftp_remove,
            commands::sftp::sftp_download,
            commands::sftp::sftp_upload,
            commands::sftp::transfer_cancel,
            commands::sftp::default_download_dir,
            commands::serial::serial_ports,
            commands::snippets::snippets_list,
            commands::snippets::snippet_save,
            commands::snippets::snippet_delete,
            commands::snippets::snippet_move,
            commands::ai::ai_status,
            commands::ai::ai_detect,
            commands::ai::ai_enable,
            commands::ai::ai_disable,
            commands::ai::ai_suggest,
            commands::ai::ai_insert,
            commands::ai::ai_engine,
            commands::ai::ai_model_download,
            commands::ai::ai_model_cancel,
            commands::ai::ai_model_delete,
            commands::ai::ai_model_import,
            commands::license::license_status,
            commands::license::license_activate,
            commands::license::license_activate_file,
            commands::license::license_remove,
            commands::scripts::scripts_list,
            commands::scripts::script_read,
            commands::scripts::script_save,
            commands::scripts::script_delete,
            commands::scripts::scripts_import,
            commands::scripts::script_export,
            commands::import::sessions_template_save,
            commands::import::sessions_import_read,
            commands::import::sessions_import_detect,
            commands::profiles::profiles_import,
            commands::scripts::scripts_python,
            commands::scripts::script_run,
            commands::scripts::script_cancel,
            commands::vault::vault_export,
            commands::vault::vault_import_inspect,
            commands::vault::vault_import,
            commands::updates::update_status,
            commands::updates::update_set_auto,
            commands::updates::update_check,
            commands::updates::update_install,
            commands::updates::app_relaunch,
        ])
        .build(tauri::generate_context!())
        .expect("no se pudo iniciar TermX")
        .run(|app, event| {
            // Al salir, el motor de IA integrado se cierra con la app (no queda huérfano).
            if let tauri::RunEvent::Exit = event {
                commands::ai::shutdown(app);
            }
        });
}
