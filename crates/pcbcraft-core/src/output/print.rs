//! Printing of output job PDFs (the "Printer" destination of a print output). The printers come from the
//! CUPS command line (`lpstat -a`), the job goes to `lp`. Only the functions that run a command touch the
//! system; the parsing and the command lines are plain functions with tests (no test prints).

use std::path::PathBuf;
use std::process::Command;

/// The printer names in `lpstat -a` output: one per line, the name is the first word
/// ("Office_Laser accepting requests since ..."). Blank lines and duplicates are dropped.
pub fn printers_from_lpstat(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some(name) = line.split_whitespace().next() else { continue };
        if name.starts_with('-') || out.iter().any(|n| n == name) {
            continue;
        }
        out.push(name.to_string());
    }
    out
}

/// The printers the system knows (empty when CUPS is not there or lists none): only PDF can be written.
pub fn printers() -> Vec<String> {
    match Command::new("lpstat").arg("-a").output() {
        Ok(out) if out.status.success() => printers_from_lpstat(&String::from_utf8_lossy(&out.stdout)),
        _ => Vec::new(),
    }
}

/// The arguments of `lp` for one PDF: the printer, the copies and the file.
pub fn lp_args(printer: &str, copies: u32, file: &str) -> Vec<String> {
    vec!["-d".into(), printer.into(), "-n".into(), copies.max(1).to_string(), file.into()]
}

/// The file the PDF of a print is written to before `lp` takes it (in the temp folder, named by the process).
pub fn temp_pdf_path(name: &str) -> PathBuf {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    std::env::temp_dir().join(format!("pcbcraft-print-{}-{clean}.pdf", std::process::id()))
}

/// Sends one PDF to `printer` with `copies` copies: writes it to a temp file and runs `lp`. Errors are
/// the text to show in the messages.
pub fn send(printer: &str, copies: u32, name: &str, pdf: &[u8]) -> Result<(), String> {
    if printer.trim().is_empty() {
        return Err("no printer chosen".into());
    }
    let path = temp_pdf_path(name);
    std::fs::write(&path, pdf).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    let file = path.display().to_string();
    let result = Command::new("lp").args(lp_args(printer, copies, &file)).output();
    let _ = std::fs::remove_file(&path);
    match result {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(format!("lp to {printer} failed: {}", String::from_utf8_lossy(&out.stderr).trim())),
        Err(e) => Err(format!("cannot run lp: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printer_names_are_the_first_word_of_each_line() {
        let text = "Office_Laser accepting requests since Mon 01 Jan\nPDF accepting requests since Tue\n\nOffice_Laser accepting requests since Mon\n";
        assert_eq!(printers_from_lpstat(text), vec!["Office_Laser".to_string(), "PDF".to_string()]);
        assert!(printers_from_lpstat("").is_empty(), "no printers, no list");
    }

    #[test]
    fn lp_gets_the_printer_copies_and_file() {
        assert_eq!(lp_args("Office", 3, "/tmp/a.pdf"), ["-d", "Office", "-n", "3", "/tmp/a.pdf"]);
        assert_eq!(lp_args("Office", 0, "a.pdf")[3], "1", "zero copies is one copy");
    }

    #[test]
    fn the_temp_name_keeps_letters_only() {
        let p = temp_pdf_path("Schematic Prints/x");
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.ends_with("-Schematic_Prints_x.pdf"), "{name}");
    }

    #[test]
    fn sending_without_a_printer_is_an_error_and_runs_nothing() {
        assert_eq!(send("  ", 1, "a", b"%PDF"), Err("no printer chosen".to_string()));
    }
}
