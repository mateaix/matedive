//! The assistant's visibility owns the brand state; focus and microphone do not.
use parking_lot::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub struct BrandState(Mutex<Option<bool>>);

pub fn tray_icon() -> tauri::image::Image<'static> {
    #[cfg(target_os = "macos")]
    return tauri::include_image!("icons/tray-template.png");
    #[cfg(not(target_os = "macos"))]
    return tauri::include_image!("icons/idle/32.png");
}

pub fn sync(app: &AppHandle) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        if let Err(err) = sync_on_main_thread(&handle) {
            eprintln!("MateDive icon update warning: {err}");
        }
    }) {
        eprintln!("MateDive icon dispatch warning: {err}");
    }
}

fn sync_on_main_thread(app: &AppHandle) -> Result<(), String> {
    let Some(state) = app.try_state::<BrandState>() else { return Ok(()) };
    let Some(window) = app.get_webview_window("main") else { return Ok(()) };
    let active = window.is_visible().map_err(|e| e.to_string())?
        && !window.is_minimized().map_err(|e| e.to_string())?;
    let mut previous = state.0.lock();
    if *previous == Some(active) {
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    dive_macos::window::set_dock_icon(if active {
        include_bytes!("../icons/active.icns")
    } else {
        include_bytes!("../icons/idle.icns")
    })?;

    #[cfg(not(target_os = "macos"))]
    {
        let icon = if active {
            tauri::include_image!("icons/active/256.png")
        } else {
            tauri::include_image!("icons/idle/256.png")
        };
        window.set_icon(icon).map_err(|e| e.to_string())?;
        if let Some(tray) = app.tray_by_id("matedive-tray") {
            let icon = if active {
                tauri::include_image!("icons/active/32.png")
            } else {
                tauri::include_image!("icons/idle/32.png")
            };
            tray.set_icon(Some(icon)).map_err(|e| e.to_string())?;
        }
    }
    *previous = Some(active);
    Ok(())
}
