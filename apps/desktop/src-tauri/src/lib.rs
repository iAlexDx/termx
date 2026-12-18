//! TermX de escritorio. Esta capa solo compone: la lógica vive en los crates
//! (`termx-session`, `termx-ssh`, `termx-fingerprint`) y se prueba sin ventana.

mod commands;
mod state;

use tracing_subscriber::EnvFilter;

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("TERMX_LOG").unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .init();

    tauri::Builder::default()
        .manage(state::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::session::open_session,
            commands::session::write_session,
            commands::session::resize_session,
            commands::session::close_session,
        ])
        .run(tauri::generate_context!())
        .expect("no se pudo iniciar TermX");
}
