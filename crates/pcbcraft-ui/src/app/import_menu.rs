//! File > Import entries that read a file into the open board: DXF Graphics, DXF Board
//! Outline, Specctra Session (SES) and IDF Board. Each picks a file and runs the core of the MCP tool of the
//! same job through `mcp_call`, so the undo step and the result are the tool's own.

use super::*;
use serde_json::{json, Value};

/// A File > Import entry that reads a file into the open board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardImport {
    /// DXF layer onto a board layer (`import_dxf_graphics`).
    DxfGraphics,
    /// The closed loop of a DXF layer as the board outline (`import_dxf_outline`).
    DxfOutline,
    /// Tracks and vias of an autorouter session (`import_ses`).
    Ses,
    /// Outline and placements of an IDF board file (`idf_apply`).
    Idf,
}

/// The DXF import dialog: the file's layers, and the board layer for graphics.
pub struct DxfImport {
    pub kind: BoardImport,
    pub path: String,
    /// The layers of the DXF file, by name.
    pub layers: Vec<String>,
    /// Index into `layers`.
    pub dxf_layer: usize,
    /// Board layers the graphics can go to (names `Layer::from_name` reads).
    pub targets: Vec<String>,
    /// Index into `targets`.
    pub target: usize,
    /// The error of the last try; the dialog stays open.
    pub error: Option<String>,
}

/// The board layers offered for DXF graphics: the layer bar's, then the keep-out and the mechanical layers.
pub fn target_names(pcb: Option<&Pcb>) -> Vec<String> {
    let mut out: Vec<String> = pcb.map(|p| p.bar_layers().iter().map(|l| l.name()).collect()).unwrap_or_default();
    let extra = std::iter::once("Keep-Out Layer".to_string()).chain((1..=16).map(|n| format!("Mechanical {n}")));
    for name in extra {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// One line for the messages from the result of an import tool.
pub fn summary(kind: BoardImport, v: &Value) -> String {
    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    match kind {
        BoardImport::DxfOutline => format!("DXF board outline set: {} corners", n("corners")),
        BoardImport::DxfGraphics => format!(
            "DXF graphics imported: {} lines, {} arcs, {} keep-outs, {} texts, {} skipped",
            n("lines"),
            n("arcs"),
            n("keepouts"),
            n("texts"),
            n("skipped")
        ),
        BoardImport::Ses => format!("Specctra session imported: {} tracks, {} vias", n("tracks"), n("vias")),
        BoardImport::Idf => format!(
            "IDF imported: {} footprints moved, outline {}",
            n("footprints_moved"),
            if v.get("outline_changed").and_then(Value::as_bool).unwrap_or(false) {
                "replaced"
            } else {
                "kept"
            }
        ),
    }
}

impl WorkbenchApp {
    /// File > Import (board entries): picks the file. SES and IDF run at once; the DXF entries first open
    /// the layer choice. Does nothing with no board open or in a screenshot run.
    pub(super) fn board_import(&mut self, kind: BoardImport) {
        if self.shot_path.is_some() {
            return;
        }
        let (title, filter, ext) = match kind {
            BoardImport::DxfGraphics | BoardImport::DxfOutline => ("Import DXF", "DXF", "dxf"),
            BoardImport::Ses => ("Import Specctra Session", "SES", "ses"),
            BoardImport::Idf => ("Import IDF Board", "IDF", "emn"),
        };
        let Some(file) = rfd::FileDialog::new().set_title(title).add_filter(filter, &[ext]).pick_file() else {
            return;
        };
        let path = file.display().to_string();
        match kind {
            BoardImport::Ses => self.run_board_import(kind, "import_ses", &json!({ "path": path })),
            BoardImport::Idf => self.run_board_import(kind, "idf_apply", &json!({ "path": path, "what": "both" })),
            BoardImport::DxfGraphics | BoardImport::DxfOutline => match self.mcp_call("dxf_read", &json!({ "path": path })) {
                Ok(v) => {
                    let layers: Vec<String> = v
                        .get("layers")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|l| l.get("name").and_then(Value::as_str)).map(str::to_string).collect())
                        .unwrap_or_default();
                    if layers.is_empty() {
                        self.info("Import", format!("{path} has no layers to import"));
                        return;
                    }
                    let targets = target_names(self.active_pcb());
                    self.dialog = Some(Dialog::DxfImport(Box::new(DxfImport {
                        kind,
                        path,
                        layers,
                        dxf_layer: 0,
                        targets,
                        target: 0,
                        error: None,
                    })));
                }
                Err(e) => self.info("Import", format!("Could not read the DXF file: {e}")),
            },
        }
    }

    /// Project > Add Existing to Project: picks PCBCraft save files (several at once) and adds the documents of
    /// each to the project (`add_existing_documents`). `pi` = None is the active project.
    pub(super) fn add_existing(&mut self, pi: Option<usize>) {
        if self.shot_path.is_some() {
            return;
        }
        let pi = pi.unwrap_or_else(|| self.active_project());
        let name = self.ws.projects[pi].name.clone();
        let Some(files) = rfd::FileDialog::new()
            .set_title("Add Existing to Project")
            .add_filter("PCBCraft save", &["json"])
            .pick_files()
        else {
            return;
        };
        for file in files {
            let path = file.display().to_string();
            match self.mcp_call("add_existing_documents", &json!({ "project": name, "path": path })) {
                Ok(v) => {
                    let added: Vec<String> = v
                        .get("added")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                        .unwrap_or_default();
                    self.info(
                        "Project",
                        format!(
                            "Added {} to {name} from {path}",
                            if added.is_empty() { "nothing".to_string() } else { added.join(", ") }
                        ),
                    );
                }
                Err(e) => self.info("Project", format!("Add existing failed for {path}: {e}")),
            }
        }
    }

    /// Runs one import tool on the open board and writes its summary to Messages.
    fn run_board_import(&mut self, kind: BoardImport, tool: &str, args: &Value) {
        match self.mcp_call(tool, args) {
            Ok(v) => self.info("Import", summary(kind, &v)),
            Err(e) => self.info("Import", format!("Import failed: {e}")),
        }
    }

    /// The DXF import dialog: OK runs the import tool with the chosen layers; Cancel closes it.
    pub(super) fn dxf_import_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::DxfImport(d) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let title = if d.kind == BoardImport::DxfOutline {
            "DXF Board Outline"
        } else {
            "DXF Graphics"
        };
        let graphics = d.kind == BoardImport::DxfGraphics;
        let mut hit = None;
        dialogs::DlgWin::new(title, shot).size([420.0, 200.0]).min_size([340.0, 170.0]).show(ctx, |ui| {
            ui.add_space(6.0);
            ui_kit::prop_row(ui, "DXF layer", |ui| {
                let text = d.layers[d.dxf_layer].clone();
                ui_kit::combo(ui, "dxf_import_layer", text, ui_kit::ComboW::Medium, |ui| {
                    for (i, name) in d.layers.iter().enumerate() {
                        if ui.selectable_label(i == d.dxf_layer, name).clicked() {
                            d.dxf_layer = i;
                        }
                    }
                });
            });
            if graphics {
                ui_kit::prop_row(ui, "Board layer", |ui| {
                    let text = d.targets[d.target].clone();
                    ui_kit::combo(ui, "dxf_import_target", text, ui_kit::ComboW::Medium, |ui| {
                        for (i, name) in d.targets.iter().enumerate() {
                            if ui.selectable_label(i == d.target, name).clicked() {
                                d.target = i;
                            }
                        }
                    });
                });
            }
            if let Some(e) = &d.error {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(e).color(ui_kit::pal::WEAK));
            }
            ui.add_space(8.0);
            ui_kit::dialog_buttons(ui, |ui| {
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                        hit = Some(1);
                    }
                    if ui_kit::fit_button(ui, "OK", &["OK", "Cancel"]).clicked() {
                        hit = Some(0);
                    }
                });
            });
        });
        match hit {
            Some(0) => {
                let mut args = json!({ "path": d.path, "dxf_layer": d.layers[d.dxf_layer] });
                let tool = if graphics {
                    args["layer"] = json!(d.targets[d.target]);
                    "import_dxf_graphics"
                } else {
                    "import_dxf_outline"
                };
                let kind = d.kind;
                match self.mcp_call(tool, &args) {
                    Ok(v) => {
                        self.info("Import", summary(kind, &v));
                        false
                    }
                    Err(e) => {
                        d.error = Some(e);
                        true
                    }
                }
            }
            Some(_) => false,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_list_has_the_keep_out_and_the_mechanical_layers_once() {
        let names = target_names(None);
        assert_eq!(names.iter().filter(|n| *n == "Keep-Out Layer").count(), 1);
        assert!(names.contains(&"Mechanical 1".to_string()));
        assert!(names.contains(&"Mechanical 16".to_string()));
        assert!(names.iter().all(|n| Layer::from_name(n).is_some()), "every offered name reads back as a layer");
    }

    #[test]
    fn summary_reads_the_counts_of_each_tool() {
        let v = json!({"tracks": 4, "vias": 2});
        assert_eq!(summary(BoardImport::Ses, &v), "Specctra session imported: 4 tracks, 2 vias");
        let v = json!({"footprints_moved": 3, "outline_changed": true});
        assert_eq!(summary(BoardImport::Idf, &v), "IDF imported: 3 footprints moved, outline replaced");
    }
}
