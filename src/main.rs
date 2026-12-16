#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod fonts;
mod ui_layout;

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

fn main() -> eframe::Result<()> {
    let settings = app::AppSettings::load();

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size(settings.window_size)
        .with_min_inner_size(ui_layout::MIN_WINDOW_SIZE)
        .with_transparent(true)
        .with_app_id("eve-weapon-intel")
        .with_icon(window_icon());

    if let Some(position) = settings.window_position {
        viewport = viewport.with_position(eframe::egui::pos2(position[0], position[1]));
    }

    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "EVE Weapon Intel",
        options,
        Box::new(move |cc| {
            fonts::install(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(eframe::egui::Visuals::dark());
            Ok(Box::new(app::EveLogApp::new(settings)))
        }),
    )
}
