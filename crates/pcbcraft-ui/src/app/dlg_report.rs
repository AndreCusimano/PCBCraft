//! The Report window: one window for every read-only report of the Active Bars (Board
//! Information, Net Lengths, Differential Pairs, Test Points, Hierarchy). It shows a title, a sortable table and
//! the Copy (tab-separated text to the clipboard) and Save CSV... buttons. A report is built by its command as
//! a `Report` and opened with `Action::ShowReport`.

use super::dialogs::DlgWin;
use super::*;
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};

/// A finished report: its window title, the column titles and the rows (one text per column).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Report {
    /// A report with these column titles and no rows yet.
    pub fn new(title: &str, columns: &[&str]) -> Report {
        Report {
            title: title.into(),
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows: vec![],
        }
    }

    /// Adds a row (missing cells are empty, extra cells are dropped).
    pub fn row(&mut self, cells: Vec<String>) {
        let mut cells = cells;
        cells.resize(self.columns.len(), String::new());
        self.rows.push(cells);
    }

    /// The report as tab-separated text, the header first (Copy).
    pub fn to_tsv(&self) -> String {
        let mut out = self.columns.join("\t");
        for r in &self.rows {
            out.push('\n');
            out.push_str(&r.join("\t"));
        }
        out
    }

    /// The report as CSV, the header first; cells with a comma, a quote or a line break are quoted.
    pub fn to_csv(&self) -> String {
        fn cell(s: &str) -> String {
            if s.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        }
        let line = |cells: &[String]| cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",");
        let mut out = line(&self.columns);
        for r in &self.rows {
            out.push('\n');
            out.push_str(&line(r));
        }
        out.push('\n');
        out
    }
}

impl WorkbenchApp {
    /// Draws the Report window; false when it was closed.
    pub(super) fn report_dialog(&mut self, ctx: &egui::Context, rep: &Report, sel: &mut Option<usize>) -> bool {
        let shot = self.shot_path.is_some();
        let mut keep = true;
        let n_cols = rep.columns.len().max(1) as f32;
        let w = (n_cols * 150.0 + 40.0).clamp(420.0, 1000.0);
        let h = (rep.rows.len() as f32 * 24.0 + 130.0).clamp(220.0, 560.0);
        DlgWin::new(&rep.title, shot)
            .size([w, h])
            .embedded_size([w, h])
            .min_size([360.0, 200.0])
            .show(ctx, |ui| {
                let n = rep.columns.len().max(1) as f32;
                let w = ((ui.available_width() - 8.0) / n).max(60.0);
                let defs: Vec<ColumnDef> = rep
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(i, c)| ColumnDef::new(format!("c{i}"), c, true, w))
                    .collect();
                let h = (ui.available_height() - 44.0).clamp(80.0, rep.rows.len() as f32 * 24.0 + 30.0);
                if rep.rows.is_empty() {
                    ui.label(egui::RichText::new("Nothing to report.").color(ui_kit::pal::WEAK));
                } else {
                    text_table(ui, "report_table", &defs, &rep.rows, sel, TextOpts::filling(h), &mut |_, _| {});
                }
                ui.add_space(6.0);
                ui_kit::dialog_buttons(ui, |ui| {
                    ui_kit::dialog_right(ui, |ui| {
                        if ui_kit::fit_button(ui, "Close", &["Close", "Copy", "Save CSV..."]).clicked() {
                            keep = false;
                        }
                        if ui_kit::fit_button(ui, "Save CSV...", &["Close", "Copy", "Save CSV..."]).clicked() && !shot {
                            let name = format!("{}.csv", rep.title.replace(['/', '\\', ':'], "_"));
                            if let Some(file) = rfd::FileDialog::new()
                                .set_title("Save report")
                                .set_file_name(name)
                                .add_filter("CSV", &["csv"])
                                .save_file()
                            {
                                match std::fs::write(&file, rep.to_csv()) {
                                    Ok(()) => self.status = format!("Saved {}", file.display()),
                                    Err(e) => self.status = format!("Could not save {}: {e}", file.display()),
                                }
                            }
                        }
                        if ui_kit::fit_button(ui, "Copy", &["Close", "Copy", "Save CSV..."]).clicked() {
                            ui.ctx().copy_text(rep.to_tsv());
                        }
                    });
                });
            });
        keep && !DlgWin::take_cancel(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_padded_to_the_columns() {
        let mut r = Report::new("Net Lengths", &["Net", "Length"]);
        r.row(vec!["GND".into()]);
        r.row(vec!["VCC".into(), "12.5 mm".into(), "extra".into()]);
        assert_eq!(
            r.rows,
            vec![vec!["GND".to_string(), String::new()], vec!["VCC".to_string(), "12.5 mm".to_string()]]
        );
    }

    #[test]
    fn copy_is_tab_separated_and_csv_is_quoted() {
        let mut r = Report::new("T", &["A", "B"]);
        r.row(vec!["x,y".into(), "say \"hi\"".into()]);
        assert_eq!(r.to_tsv(), "A\tB\nx,y\tsay \"hi\"");
        assert_eq!(r.to_csv(), "A,B\n\"x,y\",\"say \"\"hi\"\"\"\n");
    }
}
