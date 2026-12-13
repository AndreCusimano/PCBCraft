//! Edits behind the library documents: the Components, Symbols and Footprints views of one library
//! (`app/view_lib_docs.rs`). A library is self-contained: a component names only the symbols and footprints
//! of its own library, and a symbol or footprint that a component uses can't be deleted. Every change here
//! writes the library's files (`Library::save`; a library that isn't persisted is only changed in memory).

use crate::lib_edit;
use crate::library::{LibComponent, Library};
use crate::model::{builtin_footprint, builtin_symbol, pin_mismatch, FootprintDef, PinType, SymbolDef, FOOTPRINT_NAMES, SYMBOL_NAMES};
use crate::wizard;

/// `base`, or `base 2`, `base 3`, ... so that no name of `taken` is used (case ignored).
pub fn unique_name<'a>(taken: impl Iterator<Item = &'a str> + Clone, base: &str) -> String {
    let free = |n: &str| !taken.clone().any(|t| t.eq_ignore_ascii_case(n));
    if free(base) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base} {k}")).find(|n| free(n)).expect("some number is free")
}

/// Whether a component may be saved in `lib`: it has a name, its symbol (if any) is a symbol of the library,
/// and each of its footprints is a footprint of the library.
pub fn check_component(lib: &Library, c: &LibComponent) -> Result<(), String> {
    let name = c.name.trim();
    if name.is_empty() {
        return Err("The component needs a name".into());
    }
    if let Some(s) = &c.symbol {
        if !lib.symbols.iter().any(|d| &d.name == s) {
            return Err(format!("{name}: the symbol '{s}' is not in this library"));
        }
    }
    if let Some(f) = c.footprints.iter().find(|f| !lib.footprints.iter().any(|d| &d.name == *f)) {
        return Err(format!("{name}: the footprint '{f}' is not in this library"));
    }
    Ok(())
}

/// The components of `lib` that use the symbol `name`.
pub fn symbol_users(lib: &Library, name: &str) -> Vec<String> {
    lib.items
        .iter()
        .filter(|c| c.symbol.as_deref() == Some(name) || c.alt_symbols.iter().any(|s| s == name))
        .map(|c| c.name.clone())
        .collect()
}

/// The components of `lib` that use the footprint `name`.
pub fn footprint_users(lib: &Library, name: &str) -> Vec<String> {
    lib.items
        .iter()
        .filter(|c| c.footprints.iter().any(|f| f == name))
        .map(|c| c.name.clone())
        .collect()
}

fn in_use(users: &[String], name: &str) -> String {
    format!("'{name}' is used by {}: change those components first", users.join(", "))
}

/// Deletes the symbol `name` from the library. Refused while a component uses it.
pub fn delete_symbol(lib: &mut Library, name: &str) -> Result<(), String> {
    let users = symbol_users(lib, name);
    if !users.is_empty() {
        return Err(in_use(&users, name));
    }
    let i = lib
        .symbols
        .iter()
        .position(|d| d.name == name)
        .ok_or_else(|| format!("No symbol called {name} in this library"))?;
    lib.symbols.remove(i);
    lib.save()
}

/// Deletes the footprint `name` from the library. Refused while a component uses it.
pub fn delete_footprint(lib: &mut Library, name: &str) -> Result<(), String> {
    let users = footprint_users(lib, name);
    if !users.is_empty() {
        return Err(in_use(&users, name));
    }
    let i = lib
        .footprints
        .iter()
        .position(|d| d.name == name)
        .ok_or_else(|| format!("No footprint called {name} in this library"))?;
    lib.footprints.remove(i);
    lib.save()
}

/// Checks that `to` can name a symbol of `lib` (not empty, not used by another symbol; `from` may keep its name).
fn new_symbol_name(lib: &Library, from: Option<&str>, to: &str) -> Result<String, String> {
    let to = to.trim().to_string();
    if to.is_empty() {
        return Err("The symbol needs a name".into());
    }
    if lib.symbols.iter().any(|d| d.name.eq_ignore_ascii_case(&to) && Some(d.name.as_str()) != from) {
        return Err(format!("Another symbol is already called {to}"));
    }
    Ok(to)
}

/// Writes the symbol `draft` over the symbol called `from` (None: a new one). A new name is given to the
/// components that used the old one, so they keep their symbol.
pub fn save_symbol(lib: &mut Library, from: Option<&str>, draft: SymbolDef) -> Result<(), String> {
    let to = new_symbol_name(lib, from, &draft.name)?;
    if let Some(why) = pin_mismatch(&draft) {
        return Err(format!("Not saved: {why}"));
    }
    let def = SymbolDef { name: to.clone(), ..draft };
    match from.and_then(|f| lib.symbols.iter().position(|d| d.name == f)) {
        Some(i) => {
            lib.symbols[i] = def;
            if from != Some(to.as_str()) {
                let old = from.unwrap_or_default();
                for c in lib.items.iter_mut() {
                    if c.symbol.as_deref() == Some(old) {
                        c.symbol = Some(to.clone());
                    }
                    for s in c.alt_symbols.iter_mut().filter(|s| s.as_str() == old) {
                        *s = to.clone();
                    }
                }
            }
        }
        None => lib.symbols.push(def),
    }
    lib.save()
}

/// Writes the footprint `draft` over the footprint called `from` (None: a new one). A new name is given to
/// the components that used the old one (their footprint list and pin maps).
pub fn save_footprint(lib: &mut Library, from: Option<&str>, draft: FootprintDef) -> Result<(), String> {
    let to = draft.name.trim().to_string();
    if to.is_empty() {
        return Err("The footprint needs a name".into());
    }
    if lib.footprints.iter().any(|d| d.name.eq_ignore_ascii_case(&to) && Some(d.name.as_str()) != from) {
        return Err(format!("Another footprint is already called {to}"));
    }
    let def = FootprintDef {
        layers: Default::default(),
        name: to.clone(),
        ..draft
    };
    match from.and_then(|f| lib.footprints.iter().position(|d| d.name == f)) {
        Some(i) => {
            lib.footprints[i] = def;
            if let Some(old) = from.filter(|o| *o != to) {
                for c in lib.items.iter_mut() {
                    for f in c.footprints.iter_mut().filter(|f| f.as_str() == old) {
                        *f = to.clone();
                    }
                    for (f, _) in c.pin_maps.iter_mut().filter(|(f, _)| f == old) {
                        *f = to.clone();
                    }
                }
            }
        }
        None => lib.footprints.push(def),
    }
    lib.save()
}

/// A copy of the symbol `d` in `lib` under a free name (its own name when that is free).
pub fn add_symbol_copy(lib: &mut Library, d: SymbolDef) -> Result<String, String> {
    let name = unique_name(lib.symbols.iter().map(|s| s.name.as_str()), &d.name);
    lib.symbols.push(SymbolDef { name: name.clone(), ..d });
    lib.save()?;
    Ok(name)
}

/// A copy of the footprint `d` in `lib` under a free name (its own name when that is free).
pub fn add_footprint_copy(lib: &mut Library, d: FootprintDef) -> Result<String, String> {
    let name = unique_name(lib.footprints.iter().map(|f| f.name.as_str()), &d.name);
    lib.footprints.push(FootprintDef {
        layers: Default::default(),
        name: name.clone(),
        ..d
    });
    lib.save()?;
    Ok(name)
}

/// A new rectangular IC symbol with eight pins, called "New symbol" (or the next free name).
pub fn new_symbol(lib: &mut Library) -> Result<String, String> {
    let name = unique_name(lib.symbols.iter().map(|s| s.name.as_str()), "New symbol");
    let pins: Vec<(String, String, PinType)> = (1..=8).map(|n| (n.to_string(), format!("P{n}"), PinType::Passive)).collect();
    lib.symbols.push(lib_edit::ic_symbol(&name, &pins));
    lib.save()?;
    Ok(name)
}

/// A new footprint made by the footprint wizard from the preset `preset` (see `wizard::presets`).
pub fn new_footprint_from_preset(lib: &mut Library, preset: &str) -> Result<String, String> {
    let (_, pkg) = wizard::presets()
        .into_iter()
        .find(|(n, _)| *n == preset)
        .ok_or_else(|| format!("No footprint preset called {preset}"))?;
    let fp = wizard::generate(preset, &pkg)?;
    add_footprint_copy(lib, fp)
}

/// A new component: the first symbol and footprint of the library (none when it has none), no parameters.
pub fn new_component(lib: &mut Library) -> Result<String, String> {
    let name = unique_name(lib.items.iter().map(|c| c.name.as_str()), "NEW_COMPONENT");
    let c = LibComponent {
        name: name.clone(),
        symbol: lib.symbols.first().map(|s| s.name.clone()),
        footprints: lib.footprints.first().map(|f| f.name.clone()).into_iter().collect(),
        params: vec![],
        component_type: String::new(),
        ..LibComponent::blank()
    };
    lib.items.push(c);
    lib.save()?;
    Ok(name)
}

/// Writes the component `draft` over the component called `from` (None: a new one), after `check_component`.
/// Returns the saved name.
pub fn save_component(lib: &mut Library, from: Option<&str>, draft: LibComponent) -> Result<String, String> {
    check_component(lib, &draft)?;
    let name = draft.name.trim().to_string();
    lib_edit::replace_component(&mut lib.items, from, draft)?;
    lib.save()?;
    Ok(name)
}

/// The symbol `sym` and the footprint `fp` of this library, with the pad numbers of the footprint.
fn pin_map_parts(lib: &Library, sym: &str, fp: &str) -> Result<(SymbolDef, FootprintDef, Vec<String>), String> {
    let s = lib.symbol(sym).ok_or_else(|| format!("No symbol {sym}"))?;
    let f = lib.footprint(fp).ok_or_else(|| format!("No footprint {fp} in this library"))?;
    let pads = f.pads.iter().map(|p| p.number.clone()).collect();
    Ok((s, f, pads))
}

/// The pad each pin of symbol `sym` goes to with footprint `fp` (None: not mapped), in the symbol's pin order.
pub fn resolved_pins(lib: &Library, c: &LibComponent, sym: &str, fp: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let (s, _, pads) = pin_map_parts(lib, sym, fp)?;
    Ok(s.pins
        .iter()
        .map(|p| (p.number.clone(), lib_edit::pad_for_pin(c.pin_map_for(fp), &pads, &p.number)))
        .collect())
}

/// Maps pin `pin` of symbol `sym` to `pad` in the pin map of footprint `fp` of component `c` (None: the pin is not
/// mapped). The other pins keep the pads they go to now.
pub fn set_pin_pad(lib: &Library, c: &mut LibComponent, sym: &str, fp: &str, pin: &str, pad: Option<&str>) -> Result<(), String> {
    let (_, _, pads) = pin_map_parts(lib, sym, fp)?;
    let mut resolved = resolved_pins(lib, c, sym, fp)?;
    if let Some((_, q)) = resolved.iter_mut().find(|(p, _)| p == pin) {
        *q = pad.map(str::to_string);
    }
    lib_edit::write_pin_pads(c, fp, &pads, &resolved);
    Ok(())
}

/// Maps the pins of symbol `sym` to the pads of footprint `fp` with the same numbers, or the names (`lib_edit::auto_pin_map`).
/// The pins that match nothing are not mapped.
pub fn auto_pin_map(lib: &Library, c: &mut LibComponent, sym: &str, fp: &str) -> Result<(), String> {
    let (s, f, pads) = pin_map_parts(lib, sym, fp)?;
    let mapped = lib_edit::auto_pin_map(&s, &f);
    let resolved: Vec<(String, Option<String>)> = s
        .pins
        .iter()
        .map(|p| (p.number.clone(), mapped.iter().find(|(pin, _)| *pin == p.number).map(|(_, pad)| pad.clone())))
        .collect();
    lib_edit::write_pin_pads(c, fp, &pads, &resolved);
    Ok(())
}

/// The built-in symbol names the Symbols view offers to copy into the library.
pub fn builtin_symbol_names() -> Vec<&'static str> {
    SYMBOL_NAMES.iter().copied().filter(|n| builtin_symbol(n).is_some()).collect()
}

/// The built-in footprint names offered by the Footprints view.
pub fn builtin_footprint_names() -> Vec<&'static str> {
    FOOTPRINT_NAMES.iter().copied().filter(|n| builtin_footprint(n).is_some()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::model::{builtin_footprint, builtin_symbol};

    /// An unpersisted library with the given symbols and footprints (nothing is written).
    fn lib_with(symbols: Vec<SymbolDef>, footprints: Vec<FootprintDef>) -> Library {
        Library {
            dir: std::path::PathBuf::new(),
            items: vec![],
            symbols,
            footprints,
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    fn comp(name: &str, symbol: Option<&str>, footprints: &[&str]) -> LibComponent {
        LibComponent {
            name: name.into(),
            symbol: symbol.map(str::to_string),
            footprints: footprints.iter().map(|f| f.to_string()).collect(),
            ..LibComponent::blank()
        }
    }

    fn named_fp(name: &str) -> FootprintDef {
        let mut f = builtin_footprint("RES-0603").unwrap();
        f.name = name.into();
        f
    }

    fn named_sym(name: &str) -> SymbolDef {
        let mut s = builtin_symbol("Resistor").unwrap();
        s.name = name.into();
        s
    }

    /// A component may use only the footprints of its own library: one from another library is refused.
    #[test]
    fn a_component_with_a_footprint_of_another_library_is_refused() {
        let mine = lib_with(vec![named_sym("R")], vec![named_fp("MINE")]);
        assert!(check_component(&mine, &comp("R1", Some("R"), &["MINE"])).is_ok());
        let err = check_component(&mine, &comp("R1", Some("R"), &["RES-0603"])).unwrap_err();
        assert!(err.contains("'RES-0603' is not in this library"), "{err}");
        // a symbol of another library is refused the same way
        assert!(check_component(&mine, &comp("R1", Some("Resistor"), &["MINE"])).is_err());
        assert!(check_component(&mine, &comp("  ", None, &[])).is_err(), "a name is needed");
    }

    /// A symbol or footprint in use is not deleted; an unused one is.
    #[test]
    fn deleting_a_symbol_or_footprint_in_use_is_refused() {
        let mut lib = lib_with(vec![named_sym("R"), named_sym("SPARE")], vec![named_fp("F"), named_fp("SPARE_F")]);
        lib.items.push(comp("R1", Some("R"), &["F"]));
        let e = delete_symbol(&mut lib, "R").unwrap_err();
        assert!(e.contains("R1"), "{e}");
        let e = delete_footprint(&mut lib, "F").unwrap_err();
        assert!(e.contains("R1"), "{e}");
        assert_eq!(lib.symbols.len(), 2);
        assert_eq!(lib.footprints.len(), 2);
        delete_symbol(&mut lib, "SPARE").unwrap();
        delete_footprint(&mut lib, "SPARE_F").unwrap();
        assert_eq!(lib.symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["R"]);
        assert!(delete_symbol(&mut lib, "NOPE").is_err());
    }

    /// Renaming a symbol or footprint keeps the components that used it pointing at it.
    #[test]
    fn renaming_a_symbol_or_footprint_renames_its_users() {
        let mut lib = lib_with(vec![named_sym("R")], vec![named_fp("F")]);
        let mut c = comp("R1", Some("R"), &["F"]);
        c.set_pin_map_for("F", vec![("1".into(), "1".into())]);
        lib.items.push(c);
        save_symbol(&mut lib, Some("R"), named_sym("RES")).unwrap();
        save_footprint(&mut lib, Some("F"), named_fp("F2")).unwrap();
        assert_eq!(lib.items[0].symbol.as_deref(), Some("RES"));
        assert_eq!(lib.items[0].footprints, vec!["F2".to_string()]);
        assert_eq!(lib.items[0].pin_maps[0].0, "F2");
        assert!(save_symbol(&mut lib, Some("RES"), named_sym("RES")).is_ok(), "keeping the name is fine");
        save_symbol(&mut lib, None, named_sym("OTHER")).unwrap();
        assert!(save_symbol(&mut lib, Some("RES"), named_sym("OTHER")).is_err(), "taken");
    }

    /// The pin map of one footprint is filled by pad number; the other footprints keep theirs.
    #[test]
    fn auto_pin_map_fills_one_footprint_by_number() {
        let lib = lib_with(vec![named_sym("R")], vec![named_fp("A"), named_fp("B")]);
        // the symbol's pins are 1 and 2; footprints A and B have pads 1 and 2
        let mut c = comp("R1", Some("R"), &["A", "B"]);
        c.pin_map = vec![("1".into(), "2".into())];
        auto_pin_map(&lib, &mut c, "R", "A").unwrap();
        let a = resolved_pins(&lib, &c, "R", "A").unwrap();
        assert_eq!(a, vec![("1".to_string(), Some("1".to_string())), ("2".to_string(), Some("2".to_string()))]);
        let b = resolved_pins(&lib, &c, "R", "B").unwrap();
        assert_eq!(
            b,
            vec![("1".to_string(), Some("2".to_string())), ("2".to_string(), Some("2".to_string()))],
            "B keeps the default map"
        );
        assert!(auto_pin_map(&lib, &mut c, "R", "Z").is_err());
        set_pin_pad(&lib, &mut c, "R", "A", "2", None).unwrap();
        let a = resolved_pins(&lib, &c, "R", "A").unwrap();
        assert_eq!(a[1], ("2".to_string(), None), "an unmapped pin is kept as such");
        assert_eq!(a[0], ("1".to_string(), Some("1".to_string())), "the other pins keep their pads");
        assert!(set_pin_pad(&lib, &mut c, "NOPE", "A", "2", Some("2")).is_err());
    }

    #[test]
    fn copies_and_new_items_take_free_names() {
        let mut lib = lib_with(vec![named_sym("R")], vec![named_fp("F")]);
        assert_eq!(add_symbol_copy(&mut lib, named_sym("R")).unwrap(), "R 2");
        assert_eq!(add_symbol_copy(&mut lib, named_sym("X")).unwrap(), "X");
        assert_eq!(new_symbol(&mut lib).unwrap(), "New symbol");
        assert_eq!(lib.symbols.last().unwrap().pins.len(), 8);
        assert_eq!(add_footprint_copy(&mut lib, named_fp("F")).unwrap(), "F 2");
        let preset = new_footprint_from_preset(&mut lib, "SOIC-8").unwrap();
        assert_eq!(preset, "SOIC-8");
        assert!(new_footprint_from_preset(&mut lib, "NOPE").is_err());
        let c = new_component(&mut lib).unwrap();
        let made = lib.component(&c).unwrap();
        assert_eq!(made.symbol.as_deref(), Some("R"));
        assert_eq!(made.footprints, vec!["F".to_string()]);
        assert!(unique_name(["A", "A 2"].into_iter(), "A") == "A 3");
    }

    /// The library files hold what the views save: a save and a reopen in a temporary folder give it back.
    #[test]
    fn saved_items_read_back_from_the_library_folder() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-libdocs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut lib = Library::open(dir.join("Team"), true);
        save_symbol(&mut lib, None, named_sym("S1")).unwrap();
        save_footprint(&mut lib, None, named_fp("F1")).unwrap();
        save_component(&mut lib, None, comp("C1", Some("S1"), &["F1"])).unwrap();
        let back = Library::open(dir.join("Team"), true);
        assert_eq!(back.symbols.len(), 1);
        assert_eq!(back.footprints.len(), 1);
        assert_eq!(back.component("C1").unwrap().footprints, vec!["F1".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
