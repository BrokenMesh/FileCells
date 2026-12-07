// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod colors;
#[cfg(windows)]
mod install;
mod layout;
mod scan;
mod treemap;
mod treeview;
mod util;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    // A GUI exe has no console: report crashes in a message box instead of vanishing.
    std::panic::set_hook(Box::new(|info| {
        util::show_error(
            "FileCells crashed",
            &format!("FileCells ran into an unexpected error and has to close.\n\n{info}"),
        );
    }));

    // `--install` / `--uninstall` (elevated helper, Settings > Apps).
    #[cfg(windows)]
    if let Some(code) = install::handle_command_line() {
        std::process::exit(code);
    }

    // Optional: folder to scan passed on the command line (works with "Send to" / drag onto exe).
    let initial = std::env::args_os().nth(1).map(PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FileCells")
            .with_inner_size([1440.0, 880.0])
            .with_min_inner_size([720.0, 420.0])
            .with_icon(app_icon()),
        ..Default::default()
    };
    let result = eframe::run_native(
        "FileCells",
        options,
        Box::new(move |cc| Ok(Box::new(app::FileCellsApp::new(cc, initial)))),
    );
    if let Err(e) = &result {
        util::show_error(
            "FileCells could not start",
            &format!(
                "FileCells could not open its window because the graphics setup failed.\n\n\
                 FileCells needs OpenGL 2.0 or newer. This is often missing:\n\
                 \u{2022} in Remote Desktop (RDP) sessions,\n\
                 \u{2022} in virtual machines without 3D acceleration,\n\
                 \u{2022} with the \"Microsoft Basic Display Adapter\" (no graphics driver installed).\n\n\
                 Install or update the graphics driver, or run FileCells directly on the computer.\n\n\
                 Details: {e}"
            ),
        );
    }
    result
}

pub fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.interaction.tooltip_delay = 0.25;
    });
    install_system_fonts(ctx);
}

/// Uses Segoe UI on Windows and adds fallbacks so that file names in any
/// script (CJK, Korean, symbols) render instead of showing boxes.
fn install_system_fonts(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        use egui::{FontData, FontDefinitions, FontFamily};
        use std::sync::Arc;
        let dir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
            .join("Fonts");
        let mut fonts = FontDefinitions::default();
        let mut primary = Vec::new();
        let mut fallbacks = Vec::new();
        for (file, is_primary) in [
            ("segoeui.ttf", true),
            ("seguisym.ttf", false),
            ("msyh.ttc", false),
            ("malgun.ttf", false),
            ("YuGothR.ttc", false),
            ("Nirmala.ttf", false),
        ] {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                fonts.font_data.insert(file.to_owned(), Arc::new(FontData::from_owned(bytes)));
                if is_primary {
                    primary.push(file.to_owned());
                } else {
                    fallbacks.push(file.to_owned());
                }
            }
        }
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            let list = fonts.families.entry(fam.clone()).or_default();
            if fam == FontFamily::Proportional {
                for (i, p) in primary.iter().enumerate() {
                    list.insert(i, p.clone());
                }
            }
            list.extend(fallbacks.iter().cloned());
        }
        ctx.set_fonts(fonts);
    }
    #[cfg(not(windows))]
    let _ = ctx;
}

/// Small procedurally drawn treemap icon.
fn app_icon() -> egui::IconData {
    const S: u32 = 32;
    let cells: [(u32, u32, u32, u32, [u8; 3]); 5] = [
        (1, 1, 18, 30, [222, 86, 86]),
        (20, 1, 11, 14, [80, 150, 230]),
        (20, 16, 11, 8, [90, 190, 120]),
        (20, 25, 5, 6, [226, 200, 70]),
        (26, 25, 5, 6, [170, 110, 220]),
    ];
    let mut rgba = vec![0u8; (S * S * 4) as usize];
    for y in 0..S {
        for x in 0..S {
            let i = ((y * S + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[40, 44, 54, 255]);
            for &(cx, cy, w, h, c) in &cells {
                if x >= cx && x < cx + w && y >= cy && y < cy + h {
                    let shade = 1.15 - 0.45 * ((x - cx) as f32 / w as f32 + (y - cy) as f32 / h as f32) / 2.0;
                    for k in 0..3 {
                        rgba[i + k] = ((c[k] as f32) * shade).min(255.0) as u8;
                    }
                }
            }
        }
    }
    egui::IconData { rgba, width: S, height: S }
}
