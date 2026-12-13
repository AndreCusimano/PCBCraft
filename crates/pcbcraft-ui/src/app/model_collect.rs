//! 3D models of the libraries and of the project libraries, in the app (see `library_models`): the General
//! tree's "Collect 3D Models into Library", the model copies a project library takes when footprints are
//! copied into it, and the progress of the sidecar builds that run on a worker thread. The progress shows in
//! the General panel; the finished build is reported in the Messages.

use super::*;
use crate::library::Library;
use crate::library_models::{self, Report};
use crate::project::projlib_ops;
use std::sync::atomic::Ordering;

impl WorkbenchApp {
    /// Collects the models of the library in folder `dir` (General tree, MCP): the files are copied and the
    /// references rewritten now; the sidecars are built in the background (see `start_model_job`).
    pub(super) fn collect_library_models(&mut self, dir: &Path) -> Result<Report, String> {
        let persist = self.libs.persist;
        let mut lib = Library::open(dir.to_path_buf(), persist);
        if let Some(e) = lib.last_error.clone() {
            return Err(e);
        }
        let report = library_models::collect_library(&mut lib)?;
        if persist && dir == self.lib.dir {
            self.lib = Library::open(dir.to_path_buf(), true);
        }
        let label = format!("3D previews of {}", lib.name());
        self.start_model_job(label, &report.files);
        Ok(report)
    }

    /// Starts building the sidecars of `files` on a worker thread. A new job replaces a finished or running one.
    pub(super) fn start_model_job(&mut self, label: String, files: &[PathBuf]) {
        if files.is_empty() {
            return;
        }
        self.model_job = Some((label, library_models::start_prebuild(files.to_vec())));
    }

    /// The progress line of the sidecar build that runs (None when none runs). A finished build is reported
    /// once in the Messages and dropped.
    pub(super) fn model_job_line(&mut self) -> Option<String> {
        let (label, job) = self.model_job.as_ref()?;
        let (done, total) = (job.done.load(Ordering::SeqCst), job.total.load(Ordering::SeqCst));
        if job.finished.load(Ordering::SeqCst) {
            let text = format!("{label}: {done} of {total} built");
            self.model_job = None;
            self.info("3D models", text);
            return None;
        }
        Some(format!("{label}: {done} of {total}"))
    }

    /// Copies the model files of the footprints of project `pi`'s library into the project folder
    /// (`Libs/3D Models`) and rewrites their references, as one undo step. The project must be saved (it has
    /// a folder); until then the references stay as they are, and the Messages say so.
    pub(super) fn localize_projlib_models(&mut self, pi: usize) {
        let name = self.ws.projects[pi].name.clone();
        let Some(dir) = self.project_dir_on_disk(pi) else {
            let has_models = crate::project::lookup::project_library(&self.ws.projects[pi]).is_some_and(|p| p.footprints.iter().any(|f| !f.models.is_empty()));
            if has_models {
                self.info("3D models", format!("{name}: save the project to copy its 3D models into the project folder"));
            }
            return;
        };
        let lib_dir = self.libs.persist.then(|| self.lib.dir.clone());
        let doc = projlib_ops::ensure_doc(&mut self.ws, pi);
        let hist = self.projlib_hist.entry(doc).or_default();
        match projlib_ops::localize_models(&mut self.ws, pi, hist, &dir, lib_dir.as_deref()) {
            Ok(r) => {
                if r.copied + r.reused + r.rewritten > 0 {
                    self.state(doc).modified = true;
                }
                if r.copied + r.rewritten + r.missing.len() > 0 {
                    self.info("3D models", format!("{name}: {}", r.summary()));
                }
                self.start_model_job(format!("3D previews of {name}"), &r.files);
            }
            Err(e) => self.info("3D models", format!("{name}: {e}")),
        }
    }
}
