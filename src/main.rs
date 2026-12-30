#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! SQL Bubbles: build SQL by connecting keyword bubbles, then run it on a real server.
mod app;
mod canvas;
mod catalogue;
mod db;
mod map;
mod parse;
mod plan;
mod plan_view;
mod sql;
#[cfg(test)]
mod ui_tests;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("SQL Bubbles")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("sql-bubbles", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, true)))))
}
