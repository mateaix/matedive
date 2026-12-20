use dive_action::fake_backends;
use dive_governance::LocalGovernance;
use dive_protocol::Locale;
use dive_runtime::{RuntimeStatus, Session, match_instant};
use std::sync::Arc;
use tauri::State;

pub struct AppState {
    pub session: Arc<Session>,
}

#[tauri::command]
async fn get_runtime_status(state: State<'_, AppState>) -> Result<RuntimeStatus, String> {
    Ok(state.session.status().await)
}

#[tauri::command]
fn set_locale(state: State<'_, AppState>, locale: String) -> Result<Locale, String> {
    let parsed =
        Locale::normalize(&locale).ok_or_else(|| format!("unsupported locale: {locale}"))?;
    state.session.set_locale(parsed);
    Ok(parsed)
}

#[tauri::command]
async fn run_instant_command(state: State<'_, AppState>, text: String) -> Result<String, String> {
    let cmd = match_instant(&text, state.session.platform, 640.0, 400.0).ok_or_else(|| {
        "not a recognized local instant command (LLM planner wires in R4)".to_string()
    })?;
    let rec = state.session.dispatch(cmd, Some("desktop-instant".to_string())).await;
    Ok(format!("verdict={:?} executed={} via={:?}", rec.verdict, rec.executed, rec.via))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let governance = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), governance));

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState { session })
        .invoke_handler(tauri::generate_handler![
            get_runtime_status,
            set_locale,
            run_instant_command
        ])
        .run(tauri::generate_context!())
        .expect("error while running MateDive desktop");
}
