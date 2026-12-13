//! File > Export: one flat list of the project's outputs, in fabrication order. Each entry
//! asks for a folder (it starts at the project's output folder), writes its files there with the same writers
//! as the Output Job (`output::job::run` with a job of one entry), and reports each file in Messages. The DSN
//! entry calls the core of the `export_dsn` tool, which the job does not run.

use super::*;
use crate::model::{OutFile, OutputItem, OutputJob, OutputKind};
use crate::output::job;
use crate::route::dsn;

/// What a File > Export entry writes.
#[derive(Clone, Debug, PartialEq)]
pub enum ExportItem {
    /// One output of the Output Job writers.
    Job(OutputKind),
    /// Specctra Design (DSN) of the board, for an external autorouter.
    Dsn,
}

/// The output job that writes one entry: a job of one item, in the folder chosen (no sub-folder).
pub fn export_job(kind: OutputKind) -> OutputJob {
    let name = kind.label();
    OutputJob {
        name: name.clone(),
        items: vec![OutputItem {
            name,
            enabled: true,
            kind,
            folder: String::new(),
            variant: String::new(),
            settings: Default::default(),
        }],
        zip_sections: vec![],
    }
}

/// The DSN file of the project's first board: `<board name>.dsn`, the text of `route::dsn::export_dsn`.
pub fn dsn_files(project: &Project) -> Vec<OutFile> {
    project
        .docs
        .iter()
        .find_map(|d| match &d.kind {
            DocKind::Pcb(p) => Some((d.name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&d.name).to_string(), p)),
            _ => None,
        })
        .map(|(stem, p)| {
            vec![OutFile {
                name: format!("{stem}.dsn"),
                bytes: dsn::export_dsn(p, &stem).into_bytes(),
            }]
        })
        .unwrap_or_default()
}

impl WorkbenchApp {
    /// File > Export entry: asks for a folder, writes the entry's files there and reports each one.
    /// Does nothing in a screenshot run (no dialog there).
    pub(super) fn file_export(&mut self, item: ExportItem) {
        if self.shot_path.is_some() {
            return;
        }
        let pi = self.active_project();
        let pname = self.ws.projects[pi].name.clone();
        let base = self.outjob_folder(pi);
        let Some(folder) = rfd::FileDialog::new().set_title("Export to folder").set_directory(&base).pick_folder() else {
            return;
        };
        let (written, messages): (Result<Vec<String>, String>, Vec<String>) = match item {
            ExportItem::Job(kind) => match self.run_outjob_in(pi, &export_job(kind), folder.clone()) {
                Ok(rep) => (Ok(rep.files), rep.messages),
                Err(e) => (Err(e), vec![]),
            },
            ExportItem::Dsn => {
                let files = dsn_files(&self.ws.projects[pi]);
                let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
                (job::write_files(&files, &folder).map(|_| names), vec![])
            }
        };
        match written {
            Ok(names) => {
                for m in messages {
                    self.add_message(MsgClass::Info, &pname, "Export", m, None);
                }
                if names.is_empty() {
                    self.add_message(MsgClass::Info, &pname, "Export", "No file was written".into(), None);
                }
                for n in names {
                    let text = format!("Exported {}", folder.join(&n).display());
                    self.add_message(MsgClass::Info, &pname, "Export", text, None);
                }
            }
            Err(e) => self.add_message(MsgClass::Error, &pname, "Export", format!("Could not export: {e}"), None),
        }
        self.show_messages();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::model::demo_workspace;

    fn demo_project() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    fn lib() -> Library {
        // Not persisted: only the built-in components.
        Library::open(std::env::temp_dir().join("pcbcraft-export-menu-tests-unused"), false)
    }

    /// Every entry of the list that writes through the job runner, one test case each.
    fn job_kinds() -> Vec<OutputKind> {
        vec![
            OutputKind::Gerber,
            OutputKind::Drill,
            OutputKind::Odb,
            OutputKind::Ipc2581,
            OutputKind::Ipc356,
            OutputKind::PickAndPlace,
            OutputKind::Bom,
            OutputKind::TestPoints,
            OutputKind::Netlist { format: "pcbcraft".into() },
            OutputKind::Netlist { format: "csv".into() },
            OutputKind::Netlist { format: "spice".into() },
            OutputKind::SchematicPdf,
            OutputKind::BoardPdf { layers: vec![] },
            OutputKind::Step,
            OutputKind::Dxf { layers: vec![] },
            OutputKind::Idf,
        ]
    }

    #[test]
    fn each_job_entry_writes_at_least_one_file_for_the_demo_project() {
        let project = demo_project();
        let lib = lib();
        for kind in job_kinds() {
            let label = kind.label();
            let (files, messages) = job::run(&project, &export_job(kind), &lib);
            assert!(!files.is_empty(), "{label} writes no file (messages: {messages:?})");
            assert!(files.iter().all(|f| !f.name.is_empty() && !f.bytes.is_empty()), "{label}: an empty file");
        }
    }

    #[test]
    fn the_job_of_an_entry_has_one_item_in_the_chosen_folder() {
        let job = export_job(OutputKind::Gerber);
        assert_eq!(job.items.len(), 1);
        assert!(job.items[0].enabled);
        assert!(job.items[0].folder.is_empty(), "files go straight into the folder picked");
        assert!(job.zip_sections.is_empty());
    }

    #[test]
    fn the_dsn_entry_writes_the_board_as_a_dsn_file() {
        let files = dsn_files(&demo_project());
        assert_eq!(files.len(), 1, "one board, one DSN file");
        assert!(files[0].name.ends_with(".dsn"), "{}", files[0].name);
        assert!(!files[0].bytes.is_empty());
    }
}
