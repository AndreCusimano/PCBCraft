#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// The data model, connectivity, rules, routing, outputs and file exchange live in the core crate; re-exported here
// so the UI keeps its `crate::model::...` paths.
pub use pcbcraft_core::{
    board, drc, edit_ops, file_cache, history, interop, lib_docs, lib_edit, library, library_models, library_ops, library_set, mesh3d, model, netlist, output,
    part_derive, part_types, pcb_geom, power_ports, project, route, sheet_geom, units, util, wizard,
};

mod app;
mod canvas;
mod keys;
mod lod;
mod mcp;
mod named_icons;
mod pcb;
mod script;
mod sheet;
mod ui_kit;
mod view3d;

use eframe::egui;
use std::path::PathBuf;

fn kicad_to_library_cli(args: &[String], i: usize) -> i32 {
    use interop::kicad::to_library::{run, Options};
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|j| args.get(j + 1)).cloned();
    let (Some(src), Some(out)) = (args.get(i + 1).cloned(), flag("--out")) else {
        eprintln!("usage: pcbcraft --kicad-to-library <MyLibs folder> --out <folder> [--library-name NAME] [--one-per-file] [--var NAME=path]... [--report report.json] [--sample N]");
        return 2;
    };
    let mut opts = Options {
        src: PathBuf::from(src),
        sample: flag("--sample").and_then(|n| n.parse().ok()),
        library_name: flag("--library-name").unwrap_or_default(),
        one_per_file: args.iter().any(|a| a == "--one-per-file"),
        ..Default::default()
    };
    for (j, a) in args.iter().enumerate() {
        if a == "--var" {
            if let Some((k, v)) = args.get(j + 1).and_then(|s| s.split_once('=')) {
                opts.vars.insert(k.to_string(), v.to_string());
            }
        }
    }
    match run(&opts, std::path::Path::new(&out), flag("--report").as_deref().map(std::path::Path::new)) {
        Ok(r) => {
            println!(
                "components {} footprints {} with_footprint {} models found {}/{}",
                r["components"], r["footprints"], r["components_with_footprint"], r["models"]["found"], r["models"]["distinct_referenced"]
            );
            for l in r["libraries"].as_array().into_iter().flatten() {
                println!("library {} folder {} components {}", l["name"], l["folder"], l["components"]);
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // `--mcp [--port N]`: stdio bridge for AI assistants (no window of its own).
    if args.iter().any(|a| a == "--mcp") {
        let port = args
            .iter()
            .position(|a| a == "--port")
            .and_then(|i| args.get(i + 1))
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(app::saved_mcp_port);
        std::process::exit(mcp::run_stdio_bridge(port));
    }
    // `--kicad-to-library <MyLibs> --out <dir> [--library-name NAME] [--one-per-file] [--var NAME=path]...
    // [--report file.json] [--sample N]`: converts user KiCad libraries to PCBCraft library folders (no window).
    if let Some(i) = args.iter().position(|a| a == "--kicad-to-library") {
        std::process::exit(kicad_to_library_cli(&args, i));
    }
    // `--kicad-wks-to-template <file.kicad_wks> --library-dir <folder> [--name NAME] [--paper A4]`: adds a KiCad
    // worksheet to the folder's sheet templates (no window).
    if let Some(i) = args.iter().position(|a| a == "--kicad-wks-to-template") {
        std::process::exit(interop::kicad::wks::cli(&args, i));
    }
    // `--derive-templates <library folder> [--dry-run] [--report file.json]`: makes the templates of a library folder
    // from its components and fills in the components' types and parameters (no window).
    if let Some(i) = args.iter().position(|a| a == "--derive-templates") {
        std::process::exit(part_derive::cli(&args, i));
    }
    // `--convert-overbars <library folder> [--dry-run]`: KiCad `~{...}` names and texts of a library folder
    // to the overbar notation (`R\E\S\E\T\`); backups as `*.bak-overbar` (no window).
    if let Some(i) = args.iter().position(|a| a == "--convert-overbars") {
        std::process::exit(util::overbar::cli(&args, i));
    }
    let mut screenshot: Option<PathBuf> = None;
    let mut open: Vec<String> = vec![];
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--screenshot" && i + 1 < args.len() {
            screenshot = Some(PathBuf::from(&args[i + 1]));
            i += 1;
        } else if args[i] == "--open" && i + 1 < args.len() {
            open.push(args[i + 1].clone());
            i += 1;
        }
        i += 1;
    }

    let size = [1280.0, 800.0];
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_min_inner_size([720.0, 480.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_title(app::APP_NAME)
            .with_icon(app::window_icon()),
        // Depth buffer and multisampling for the GL 3D view (view3d).
        depth_buffer: 24,
        multisampling: 0, // 4 smooths the GL 3D edges but changes every 2D frame; kept 0 so screenshots stay comparable
        ..Default::default()
    };
    eframe::run_native(
        app::APP_NAME,
        options,
        Box::new(move |cc| {
            view3d::set_gl_available(cc.gl.is_some());
            // A model finished loading on a worker thread: redraw the views that wait for it.
            let ctx = cc.egui_ctx.clone();
            mesh3d::model_paths::set_repaint_hook(move || ctx.request_repaint());
            Ok(Box::new(app::WorkbenchApp::new(cc, screenshot, open)))
        }),
    )
}
