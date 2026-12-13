//! `sym-lib-table` / `fp-lib-table` and the stock library folders.
//!
//! Format (public KiCad file-format notes): a list `(sym_lib_table (version 7) (lib (name ..) (type ..)
//! (uri ..) (options ..) (descr ..) [(disabled)] [(hidden)]) ...)`. Paths may use `${VAR}` or `$(VAR)`.

use crate::interop::sexpr;
use std::path::PathBuf;

/// One library entry: nickname, kind ("KiCad", "Table" for a nested table file), resolved path, description.
#[derive(Clone, Debug, PartialEq)]
pub struct LibEntry {
    pub name: String,
    pub kind: String,
    pub uri: String,
    pub path: std::path::PathBuf,
    pub descr: String,
}

/// Entries of a library table file, with `${VAR}` paths resolved by `env` (KICAD9_SYMBOL_DIR etc.).
/// Disabled entries are left out (KiCad doesn't load them). A variable `env` doesn't know stays in the
/// path as written, so the caller can report the missing library.
pub fn read_table(text: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<Vec<LibEntry>, String> {
    let root = sexpr::parse(text)?;
    match root.head() {
        Some("sym_lib_table") | Some("fp_lib_table") => {}
        other => return Err(format!("not a library table (starts with {other:?})")),
    }
    let mut out = vec![];
    for lib in root.children("lib") {
        if lib.has_flag("disabled") || lib.child("disabled").is_some() {
            continue;
        }
        let name = lib.value("name").unwrap_or_default().to_string();
        if name.is_empty() {
            continue;
        }
        let kind = lib.value("type").unwrap_or("KiCad").to_string();
        let uri = lib.value("uri").unwrap_or_default().to_string();
        let descr = lib.value("descr").unwrap_or_default().to_string();
        let path = PathBuf::from(expand_vars(&uri, env));
        out.push(LibEntry { name, kind, uri, path, descr });
    }
    Ok(out)
}

/// Replaces every `${NAME}` and `$(NAME)` that `env` knows; unknown names are kept as written.
pub fn expand_vars(s: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("${") || rest.starts_with("$(") {
            let close = if rest.as_bytes()[1] == b'{' { '}' } else { ')' };
            if let Some(end) = rest[2..].find(close) {
                let var = &rest[2..2 + end];
                let whole = 3 + end;
                match env(var) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&rest[..whole]),
                }
                i += whole;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"(sym_lib_table
  (version 7)
  (lib (name "Device")(type "KiCad")(uri "${KICAD8_SYMBOL_DIR}/Device.kicad_sym")(options "")(descr "Generic devices"))
  (lib (name "Mine")(type "KiCad")(uri "$(KIPRJMOD)/libs/Mine.kicad_sym")(options "")(descr ""))
  (lib (name "Off")(type "KiCad")(uri "${KICAD8_SYMBOL_DIR}/Off.kicad_sym")(options "")(descr "")(disabled))
  (lib (name "Kept")(type "Legacy")(uri "${NOT_SET_ANYWHERE}/x.lib")(options "")(descr "")(hidden))
  (lib (name "Nested")(type "Table")(uri "/shared/template/sym-lib-table")(options "")(descr ""))
)"#;

    fn env(name: &str) -> Option<String> {
        match name {
            "KICAD8_SYMBOL_DIR" => Some("/opt/kicad/symbols".into()),
            "KIPRJMOD" => Some("/work/board".into()),
            _ => None,
        }
    }

    #[test]
    fn table_entries_resolve_variables_and_skip_disabled() {
        let libs = read_table(TABLE, &env).unwrap();
        let names: Vec<&str> = libs.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Device", "Mine", "Kept", "Nested"]);
        assert_eq!(libs[0].path, PathBuf::from("/opt/kicad/symbols/Device.kicad_sym"));
        assert_eq!(libs[0].descr, "Generic devices");
        assert_eq!(libs[1].path, PathBuf::from("/work/board/libs/Mine.kicad_sym"));
        assert_eq!(libs[2].kind, "Legacy");
        assert_eq!(libs[2].path, PathBuf::from("${NOT_SET_ANYWHERE}/x.lib"));
        assert_eq!(libs[3].kind, "Table");
    }

    #[test]
    fn fp_table_and_bad_input() {
        let t =
            r#"(fp_lib_table (version 7) (lib (name "Resistor_SMD")(type "KiCad")(uri "${KICAD8_FOOTPRINT_DIR}/Resistor_SMD.pretty")(options "")(descr "")))"#;
        let libs = read_table(t, &|_| None).unwrap();
        assert_eq!(libs.len(), 1);
        assert_eq!(libs[0].path, PathBuf::from("${KICAD8_FOOTPRINT_DIR}/Resistor_SMD.pretty"));
        assert!(read_table("(kicad_pcb (version 1))", &env).is_err());
        assert!(read_table("(sym_lib_table (lib", &env).is_err());
    }

    #[test]
    fn expand_vars_forms() {
        assert_eq!(expand_vars("a/${X}/b", &|_| Some("1".into())), "a/1/b");
        assert_eq!(expand_vars("$(X)$(Y)", &|v| (v == "X").then(|| "x".to_string())), "x$(Y)");
        assert_eq!(expand_vars("price $5 ünï ${", &|_| None), "price $5 ünï ${");
    }
}
