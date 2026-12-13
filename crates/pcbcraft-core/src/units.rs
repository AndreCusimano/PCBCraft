//! Integer board lengths: 1 nm resolution, 1 mm = 1_000_000 nm.
use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Nm(pub i64);

pub const NM_PER_MM: f64 = 1_000_000.0;

impl Nm {
    pub const ZERO: Nm = Nm(0);
    /// Exact conversion from a millimetre value written in f64 (literals, JSON); rounds to 1 nm.
    pub fn from_mm(mm: f64) -> Nm {
        Nm((mm * NM_PER_MM).round() as i64)
    }
    /// From an f32 millimetre value coming from the UI / the toolkit. An f32 carries ~7 digits, so the
    /// result is rounded to whole 10 nm to drop float noise (16.54f32 -> 16_540_000, not 16_540_001).
    pub fn from_mm_f32(mm: f32) -> Nm {
        Nm(((mm as f64 * NM_PER_MM) / 10.0).round() as i64 * 10)
    }
    pub fn mm64(self) -> f64 {
        self.0 as f64 / NM_PER_MM
    }
    pub fn mm(self) -> f32 {
        self.mm64() as f32
    }
}

impl Add for Nm {
    type Output = Nm;
    fn add(self, o: Nm) -> Nm {
        Nm(self.0 + o.0)
    }
}

impl Sub for Nm {
    type Output = Nm;
    fn sub(self, o: Nm) -> Nm {
        Nm(self.0 - o.0)
    }
}

impl Neg for Nm {
    type Output = Nm;
    fn neg(self) -> Nm {
        Nm(-self.0)
    }
}

impl AddAssign for Nm {
    fn add_assign(&mut self, o: Nm) {
        self.0 += o.0;
    }
}

impl SubAssign for Nm {
    fn sub_assign(&mut self, o: Nm) {
        self.0 -= o.0;
    }
}

impl Mul<i64> for Nm {
    type Output = Nm;
    fn mul(self, k: i64) -> Nm {
        Nm(self.0 * k)
    }
}

impl Div<i64> for Nm {
    type Output = Nm;
    fn div(self, k: i64) -> Nm {
        Nm(self.0 / k)
    }
}

/// A board point: x, y in nanometres.
pub type Pt = [Nm; 2];

pub fn pt_mm(p: Pt) -> [f32; 2] {
    [p[0].mm(), p[1].mm()]
}

pub fn pt_from_mm_f32(p: [f32; 2]) -> Pt {
    [Nm::from_mm_f32(p[0]), Nm::from_mm_f32(p[1])]
}

/// A number with at most `digits` decimals: trailing zeros and a bare point are dropped, and "-0" reads "0".
pub fn trim_num(x: f64, digits: usize) -> String {
    let s = format!("{x:.digits$}");
    let t = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s.as_str()
    };
    if t.is_empty() || t == "-0" {
        "0".to_string()
    } else {
        t.to_string()
    }
}

/// The one length format of the Properties panels and menus: "2.54 mm" (millimetres) or "10 mil" (mils),
/// at most 3 decimals, a space before the unit. `mm` is the length in millimetres.
pub fn len_label(mm: f64, mm_unit: bool) -> String {
    if mm_unit {
        format!("{} mm", trim_num(mm, 3))
    } else {
        format!("{} mil", trim_num(mm / 0.0254, 3))
    }
}

/// A length in millimetres shown in inches: "0.1 in" (at most 3 decimals).
pub fn len_label_inch(mm: f64) -> String {
    format!("{} in", trim_num(mm / 25.4, 3))
}

/// The one angle format: "180°", "-90°", "0°" (at most 2 decimals, never "-0°").
pub fn angle_label(deg: f64) -> String {
    format!("{}°", trim_num(deg, 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(Nm::from_mm(16.54), Nm(16_540_000));
        assert_eq!(Nm::from_mm_f32(16.54), Nm(16_540_000));
        assert_eq!(Nm::from_mm_f32(0.25), Nm(250_000));
        assert_eq!(Nm(16_540_000).mm(), 16.54f32);
    }

    #[test]
    fn serde_is_plain_integer() {
        assert_eq!(serde_json::to_string(&Nm(5)).unwrap(), "5");
        let back: Nm = serde_json::from_str("5").unwrap();
        assert_eq!(back, Nm(5));
    }

    #[test]
    fn one_length_and_angle_format() {
        assert_eq!(len_label(2.54, true), "2.54 mm");
        assert_eq!(len_label(0.3, true), "0.3 mm");
        assert_eq!(len_label(0.0, true), "0 mm");
        assert_eq!(len_label(-0.0, true), "0 mm");
        assert_eq!(len_label(1.23456, true), "1.235 mm", "at most 3 decimals");
        assert_eq!(len_label(0.254, false), "10 mil");
        assert_eq!(len_label_inch(25.4), "1 in");
        assert_eq!(angle_label(180.0), "180°");
        assert_eq!(angle_label(-0.0), "0°");
        assert_eq!(angle_label(-0.001), "0°", "rounds to zero, no -0");
        assert_eq!(angle_label(-90.0), "-90°");
        assert_eq!(angle_label(22.5), "22.5°");
    }
}
