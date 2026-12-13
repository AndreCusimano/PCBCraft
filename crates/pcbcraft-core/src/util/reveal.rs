//! "Explore": shows a file or folder in the system file manager, with the file selected where the system
//! allows it.

use std::path::Path;
use std::process::Command;

/// The program and arguments that show `path` in the file manager of `os` (the names of
/// `std::env::consts::OS`). macOS selects the file (`open -R`), Windows selects it (`explorer /select,`);
/// other systems open the folder: the file's parent, or the folder itself when `is_dir`.
pub fn reveal_command(os: &str, path: &Path, is_dir: bool) -> (String, Vec<String>) {
    let shown = path.display().to_string();
    match os {
        "macos" => ("open".into(), vec!["-R".into(), shown]),
        "windows" => ("explorer".into(), vec![format!("/select,{shown}")]),
        _ => {
            let folder = if is_dir {
                path.to_path_buf()
            } else {
                path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.to_path_buf())
            };
            ("xdg-open".into(), vec![folder.display().to_string()])
        }
    }
}

/// Shows `path` in the system file manager. The program is started and not waited for. Errors: the path is
/// not on disk, or the file manager could not be started.
pub fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("{} is not on disk", path.display()));
    }
    let (program, args) = reveal_command(std::env::consts::OS, path, path.is_dir());
    Command::new(&program)
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {}: {e}", program))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn macos_selects_the_file() {
        let (p, a) = reveal_command("macos", Path::new("/Users/me/Docs/Sensor/Sensor.PrjPcb"), false);
        assert_eq!(p, "open");
        assert_eq!(a, vec!["-R", "/Users/me/Docs/Sensor/Sensor.PrjPcb"]);
    }

    #[test]
    fn windows_selects_the_file() {
        let (p, a) = reveal_command("windows", Path::new("C:\\Projects\\Sensor.PrjPcb"), false);
        assert_eq!(p, "explorer");
        assert_eq!(a, vec!["/select,C:\\Projects\\Sensor.PrjPcb"]);
    }

    #[test]
    fn linux_opens_the_parent_of_a_file() {
        let (p, a) = reveal_command("linux", Path::new("/home/me/Sensor/Sensor.SchDoc"), false);
        assert_eq!(p, "xdg-open");
        assert_eq!(a, vec!["/home/me/Sensor"]);
    }

    #[test]
    fn linux_opens_a_folder_itself() {
        let (p, a) = reveal_command("linux", Path::new("/home/me/Sensor"), true);
        assert_eq!(p, "xdg-open");
        assert_eq!(a, vec!["/home/me/Sensor"]);
    }

    #[test]
    fn a_path_without_parent_is_passed_as_it_is() {
        let (_, a) = reveal_command("linux", &PathBuf::from("/"), false);
        assert_eq!(a, vec!["/"]);
    }

    #[test]
    fn a_missing_path_is_an_error_before_anything_starts() {
        let err = reveal_in_file_manager(Path::new("/definitely/not/here/file.PrjPcb")).unwrap_err();
        assert!(err.contains("not on disk"), "{err}");
    }
}
