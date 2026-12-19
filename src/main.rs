#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod damage;
mod fonts;
mod focus;
mod native_visibility;
#[cfg(any(target_os = "macos", test))]
mod macos_geometry;
mod outgoing;
mod outgoing_window;
mod hotkey;
mod profiles;
mod log_discovery;
mod neutralizer;
mod overlay;
mod ui_layout;
#[cfg(target_os = "windows")]
mod windows_window;

const ICON_EDGE: u32 = 128;
const ICON_PIXELS: &[u8; (ICON_EDGE * ICON_EDGE * 4) as usize] =
    include_bytes!("../assets/window-icon.rgba");

fn window_icon() -> eframe::egui::IconData {
    eframe::egui::IconData {
        rgba: ICON_PIXELS.to_vec(),
        width: ICON_EDGE,
        height: ICON_EDGE,
    }
}

fn window_title(character: Option<&str>) -> String {
    character.map_or_else(
        || "EVEWM".to_owned(),
        |name| format!("EVEWM - {name}"),
    )
}

fn main() -> eframe::Result<()> {
    #[cfg(target_os = "windows")]
    let startup_area = windows_window::active_work_area();
    let launch_ms = damage::utc_now_millis();
    let character = match profiles::parse_launch_args(std::env::args().skip(1)) {
        Ok(profiles::LaunchArgs::Run(character)) => character,
        Ok(profiles::LaunchArgs::Help) => {
            println!("Usage: eve-weapon-intel [--character] [\"Character Name\"]");
            return Ok(());
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    let store = profiles::SettingsStore::system(character);
    let settings = store.load();
    let title = window_title(store.character());

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(title.clone())
        .with_inner_size(settings.window_size)
        .with_min_inner_size(ui_layout::MIN_WINDOW_SIZE)
        .with_transparent(true)
        .with_app_id("eve-weapon-intel")
        .with_icon(window_icon());

    // Existing logical outer positions are still honored for legacy
    // configurations. Windows physical client positions are installed by
    // the native placement layer after HWND creation, not by winit.
    if !cfg!(target_os = "windows") || settings.windows_client_position.is_none() {
        let position = settings.window_position;
        #[cfg(target_os = "macos")]
        let position = position.or(settings.macos_client_position);
        if let Some(position) = position {
            viewport = viewport.with_position(eframe::egui::pos2(position[0], position[1]));
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(eframe::egui::Visuals::dark());
            let mut app = app::EveLogApp::new_with_store(settings, store, launch_ms);
            #[cfg(target_os = "windows")]
            app.set_windows_startup_area(startup_area);
            app.enable_global_shortcut();
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::window_title;

    #[test]
    fn title_uses_launch_character_without_renaming_it() {
        assert_eq!(window_title(None), "EVEWM");
        assert_eq!(window_title(Some("Char Alpha")), "EVEWM - Char Alpha");
        assert_eq!(window_title(Some("Пилот Beta")), "EVEWM - Пилот Beta");
    }
}
