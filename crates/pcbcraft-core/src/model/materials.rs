//! Material library of the stack-up: generic dielectrics, prepregs, cores, copper
//! foils, solder mask and coverlay. Values are rounded typical ranges from public datasheets, with
//! generic names (no trade names). Dk and Df are at 1 GHz. The library serializes to JSON, so a
//! user file can add or replace entries (`MaterialLibrary::merged`).

use crate::units::Nm;
use serde::{Deserialize, Serialize};

/// What a material is used for in the stack.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum MaterialClass {
    /// Fully cured laminate with copper on both sides (a core).
    Core,
    /// Partly cured glass-resin sheet, bonded between cores or as a build-up layer.
    Prepreg,
    /// Copper foil.
    Copper,
    /// Liquid photo-imageable solder mask.
    SolderMask,
    /// Polyimide cover film for flexible boards.
    Coverlay,
}

impl MaterialClass {
    pub fn label(self) -> &'static str {
        match self {
            MaterialClass::Core => "Core",
            MaterialClass::Prepreg => "Prepreg",
            MaterialClass::Copper => "Copper",
            MaterialClass::SolderMask => "Solder Mask",
            MaterialClass::Coverlay => "Coverlay",
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    pub class: MaterialClass,
    /// Relative permittivity at 1 GHz (0 for copper).
    pub dk: f32,
    /// Loss tangent at 1 GHz (0 for copper).
    pub df: f32,
    /// Typical thickness: the core or film thickness, the foil weight or the mask thickness.
    pub thickness: Nm,
    /// Catalogued thicknesses of a core (empty for other classes).
    #[serde(default)]
    pub thickness_options: Vec<Nm>,
    /// Resin content of a prepreg style in percent (0 when not a prepreg).
    #[serde(default)]
    pub resin_pct: f32,
    #[serde(default)]
    pub note: String,
}

/// A list of materials. The built-in list is `MaterialLibrary::builtin()`.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct MaterialLibrary {
    pub materials: Vec<Material>,
}

/// Names of the built-in materials the presets use.
pub const CORE_FR4: &str = "FR-4 mid-Tg";
pub const PREPREG_106: &str = "Prepreg 106";
pub const PREPREG_1080: &str = "Prepreg 1080";
pub const PREPREG_2116: &str = "Prepreg 2116";
pub const PREPREG_7628: &str = "Prepreg 7628";
pub const BUILD_UP_FILM: &str = "Build-up film";
pub const COPPER_1OZ: &str = "Copper 1 oz";
pub const SOLDER_MASK: &str = "Solder mask";

/// Standard core thicknesses offered for rigid cores, 0.10 to 1.50 mm.
pub const CORE_THICKNESSES_MM: [f64; 12] = [0.10, 0.13, 0.15, 0.20, 0.25, 0.36, 0.51, 0.71, 0.80, 1.00, 1.20, 1.50];

fn mm_list(values: &[f64]) -> Vec<Nm> {
    values.iter().map(|v| Nm::from_mm(*v)).collect()
}

fn mat(name: &str, class: MaterialClass, dk: f32, df: f32, thickness_mm: f64, note: &str) -> Material {
    Material {
        name: name.into(),
        class,
        dk,
        df,
        thickness: Nm::from_mm(thickness_mm),
        thickness_options: vec![],
        resin_pct: 0.0,
        note: note.into(),
    }
}

fn core(name: &str, dk: f32, df: f32, note: &str) -> Material {
    Material {
        thickness_options: mm_list(&CORE_THICKNESSES_MM),
        ..mat(name, MaterialClass::Core, dk, df, 0.20, note)
    }
}

fn prepreg(name: &str, dk: f32, df: f32, thickness_mm: f64, resin_pct: f32) -> Material {
    Material {
        resin_pct,
        ..mat(
            name,
            MaterialClass::Prepreg,
            dk,
            df,
            thickness_mm,
            "Glass-resin style; nominal pressed thickness",
        )
    }
}

fn copper(name: &str, thickness_um: f64) -> Material {
    Material {
        thickness: Nm::from_mm(thickness_um / 1000.0),
        ..mat(name, MaterialClass::Copper, 0.0, 0.0, 0.0, "Copper foil")
    }
}

impl MaterialLibrary {
    /// The built-in generic materials.
    pub fn builtin() -> MaterialLibrary {
        let flex_options = mm_list(&[0.0125, 0.025, 0.05, 0.075, 0.10]);
        let materials = vec![
            core("FR-4 standard", 4.5, 0.020, "Standard Tg (about 130-140 C); general purpose up to a few GHz"),
            core(CORE_FR4, 4.3, 0.018, "Mid Tg (about 150-170 C); the default rigid core"),
            core("FR-4 high-Tg", 4.2, 0.016, "High Tg (170 C and above); lead-free assembly"),
            core("Low-loss laminate", 3.6, 0.006, "Generic low-loss epoxy/hydrocarbon, for multi-GHz digital"),
            core("PTFE composite", 3.0, 0.002, "Generic PTFE with woven glass, for RF and microwave"),
            core("Ceramic-filled PTFE", 3.5, 0.0025, "Generic ceramic-filled PTFE, stable Dk over temperature"),
            Material {
                thickness_options: flex_options,
                ..mat(
                    "Polyimide (flex)",
                    MaterialClass::Core,
                    3.4,
                    0.008,
                    0.025,
                    "Flexible polyimide core, copper on both sides",
                )
            },
            prepreg(PREPREG_106, 4.1, 0.020, 0.050, 74.0),
            prepreg(PREPREG_1080, 4.2, 0.020, 0.065, 65.0),
            prepreg(PREPREG_2116, 4.3, 0.019, 0.105, 55.0),
            prepreg(PREPREG_7628, 4.4, 0.018, 0.180, 45.0),
            mat(
                BUILD_UP_FILM,
                MaterialClass::Prepreg,
                3.4,
                0.012,
                0.075,
                "Resin film for laser microvia build-up layers",
            ),
            copper("Copper 0.5 oz", 17.5),
            copper("Copper 1 oz", 35.0),
            copper("Copper 2 oz", 70.0),
            mat(SOLDER_MASK, MaterialClass::SolderMask, 3.5, 0.030, 0.010, "Generic liquid photo-imageable mask"),
            mat(
                "Polyimide coverlay",
                MaterialClass::Coverlay,
                3.4,
                0.010,
                0.025,
                "Polyimide cover film; adhesive layer not included",
            ),
        ];
        MaterialLibrary { materials }
    }

    /// The material with this name (case-insensitive).
    pub fn find(&self, name: &str) -> Option<&Material> {
        self.materials.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// Materials of one class, in library order.
    pub fn of_class(&self, class: MaterialClass) -> Vec<&Material> {
        self.materials.iter().filter(|m| m.class == class).collect()
    }

    /// This library with the entries of `user` added: an entry with the same name (case-insensitive)
    /// replaces the built-in one, a new name is appended.
    pub fn merged(mut self, user: MaterialLibrary) -> MaterialLibrary {
        for m in user.materials {
            match self.materials.iter_mut().find(|x| x.name.eq_ignore_ascii_case(&m.name)) {
                Some(slot) => *slot = m,
                None => self.materials.push(m),
            }
        }
        self
    }

    /// Parses a library file (`{"materials": [...]}`).
    pub fn from_json(text: &str) -> Result<MaterialLibrary, String> {
        serde_json::from_str(text).map_err(|e| format!("Not a material library: {e}"))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_names_are_unique_and_presets_find_their_materials() {
        let lib = MaterialLibrary::builtin();
        let mut names: Vec<String> = lib.materials.iter().map(|m| m.name.to_ascii_lowercase()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), lib.materials.len());
        for n in [
            CORE_FR4,
            PREPREG_106,
            PREPREG_1080,
            PREPREG_2116,
            PREPREG_7628,
            BUILD_UP_FILM,
            COPPER_1OZ,
            SOLDER_MASK,
        ] {
            assert!(lib.find(n).is_some(), "missing {n}");
        }
        assert!(lib.find("fr-4 MID-TG").is_some(), "lookup ignores case");
    }

    #[test]
    fn copper_weights_are_17_35_70_micrometres() {
        let lib = MaterialLibrary::builtin();
        assert_eq!(lib.find("Copper 0.5 oz").unwrap().thickness, Nm(17_500));
        assert_eq!(lib.find("Copper 1 oz").unwrap().thickness, Nm(35_000));
        assert_eq!(lib.find("Copper 2 oz").unwrap().thickness, Nm(70_000));
        assert_eq!(MaterialClass::SolderMask.label(), "Solder Mask");
    }

    #[test]
    fn dielectric_values_are_in_public_ranges() {
        let lib = MaterialLibrary::builtin();
        for c in lib.of_class(MaterialClass::Core).into_iter().chain(lib.of_class(MaterialClass::Prepreg)) {
            assert!(c.dk > 2.5 && c.dk < 4.8, "{} dk {}", c.name, c.dk);
            assert!(c.df > 0.0 && c.df < 0.03, "{} df {}", c.name, c.df);
        }
        // Loss falls as Tg rises through the FR-4 family; PTFE is the lowest-loss rigid core.
        let df = |n: &str| lib.find(n).unwrap().df;
        assert!(df("FR-4 standard") > df(CORE_FR4));
        assert!(df(CORE_FR4) > df("FR-4 high-Tg"));
        assert!(df("PTFE composite") < df("Low-loss laminate"));
        assert!(lib.find("PTFE composite").unwrap().dk < 3.2);
    }

    #[test]
    fn prepreg_styles_thicken_and_lose_resin_in_order() {
        let lib = MaterialLibrary::builtin();
        let styles = [PREPREG_106, PREPREG_1080, PREPREG_2116, PREPREG_7628].map(|n| lib.find(n).unwrap().clone());
        for w in styles.windows(2) {
            assert!(w[0].thickness < w[1].thickness, "{} thinner than {}", w[1].name, w[0].name);
            assert!(w[0].resin_pct > w[1].resin_pct, "{} has more resin than {}", w[1].name, w[0].name);
        }
    }

    #[test]
    fn core_options_cover_0_1_to_1_5_mm() {
        let lib = MaterialLibrary::builtin();
        let opts = &lib.find(CORE_FR4).unwrap().thickness_options;
        assert_eq!(opts.first(), Some(&Nm::from_mm(0.10)));
        assert_eq!(opts.last(), Some(&Nm::from_mm(1.50)));
        assert!(opts.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn library_round_trips_through_json_and_user_entries_extend_it() {
        let lib = MaterialLibrary::builtin();
        let back = MaterialLibrary::from_json(&lib.to_json()).unwrap();
        assert_eq!(back, lib);

        let user_text = r#"{"materials": [
            {"name": "My laminate", "class": "Core", "dk": 3.8, "df": 0.009, "thickness": 200000},
            {"name": "fr-4 standard", "class": "Core", "dk": 4.6, "df": 0.022, "thickness": 200000}
        ]}"#;
        let user = MaterialLibrary::from_json(user_text).unwrap();
        let merged = lib.clone().merged(user);
        assert_eq!(merged.materials.len(), lib.materials.len() + 1);
        assert_eq!(merged.find("My laminate").unwrap().dk, 3.8);
        assert_eq!(merged.find("FR-4 standard").unwrap().dk, 4.6);
        assert!(
            merged.find("FR-4 standard").unwrap().thickness_options.is_empty(),
            "a user entry replaces the built-in one"
        );
    }

    #[test]
    fn invalid_library_file_is_an_error() {
        assert!(MaterialLibrary::from_json("{\"materials\": 3}").is_err());
        assert!(MaterialLibrary::from_json("not json").is_err());
    }
}
