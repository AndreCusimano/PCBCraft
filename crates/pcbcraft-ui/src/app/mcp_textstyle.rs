//! MCP tool for the look of board texts (format 17): the anchor, colour, size, font and style of a
//! string or of a footprint designator. Add tool schemas to `tools()` and handle them in `call_textstyle`.

use super::*;
use crate::model::{Pcb, TextStyle};
use crate::pcb::text_style;
use crate::pcb::PcbSel;
use crate::units::Nm;
use serde_json::{json, Map, Value};

/// Keys of a style object (the fields of `TextStyle`).
const STYLE_KEYS: [&str; 7] = ["align", "valign", "color", "size", "font", "bold", "italic"];

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "set_pcb_text_style",
        "description": "Sets the look of one board text: a string (target \"text:N\", N the index in the board's texts) or a footprint designator (target \"fp:U1:designator\", by the footprint's designator). style is an object with any of: align (Left, Center, Right) and valign (Top, Middle, Bottom) for the 3 x 3 anchor; color ([r, g, b, a], or null for the layer colour, on screen only); size (designator height in mm, or null; for a string the height in mm is set, as the Text Height field); font (\"\" for the default face, \"Mono\"); bold; italic. Keys not given keep their value. One undo step. Gerber and plotted output use the anchor, the height and the weight and slant where they can; the colour and the font name are not plotted.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                "target": {"type": "string", "description": "\"text:N\" for a string, or \"fp:<designator>:designator\" for a footprint's designator"},
                "style": {"type": "object", "description": "The fields to set: align, valign, color, size, font, bold, italic"}
            },
            "required": ["target", "style"]
        }
    })]
}

/// The object a target names on `pcb`: `text:N` or `fp:<designator>:designator`.
fn resolve_target(pcb: &Pcb, target: &str) -> Result<PcbSel, String> {
    let parts: Vec<&str> = target.split(':').collect();
    match parts.as_slice() {
        ["text", n] => {
            let i: usize = n.parse().map_err(|_| format!("'{target}': the index of a text is a number"))?;
            if i < pcb.texts.len() {
                Ok(PcbSel::Text(i))
            } else {
                Err(format!("No text {i} on this board"))
            }
        }
        ["fp", des, "designator"] => pcb
            .footprints
            .iter()
            .position(|f| f.designator == *des)
            .map(PcbSel::FpDesignator)
            .ok_or_else(|| format!("No footprint {des} on this board")),
        _ => Err(format!("Unknown target '{target}': use text:N or fp:<designator>:designator")),
    }
}

/// The style after `style` is applied: the current one (or the object's default anchor when it has none)
/// with the given keys replaced. A string's size is its height, so it is left out of the style.
fn merged(current: Option<TextStyle>, sel: PcbSel, style: &Value) -> Result<(TextStyle, Option<f32>), String> {
    let obj = style.as_object().ok_or("'style' must be an object")?;
    if let Some(k) = obj.keys().find(|k| !STYLE_KEYS.contains(&k.as_str())) {
        return Err(format!("Unknown style key '{k}': use {}", STYLE_KEYS.join(", ")));
    }
    let (ba, bv) = text_style::default_anchor(sel);
    let base = current.unwrap_or(TextStyle {
        align: ba,
        valign: bv,
        ..TextStyle::default()
    });
    let mut map: Map<String, Value> = serde_json::to_value(&base).map_err(|e| e.to_string())?.as_object().cloned().unwrap_or_default();
    for (k, v) in obj {
        map.insert(k.clone(), v.clone());
    }
    let mut out: TextStyle = serde_json::from_value(Value::Object(map)).map_err(|e| format!("Bad style: {e}"))?;
    // The height of a string is its own field; the style's size is for designators only.
    let height = if matches!(sel, PcbSel::Text(_)) { out.size.take() } else { None };
    Ok((out, height))
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_textstyle(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "set_pcb_text_style" => Some(self.mcp_set_pcb_text_style(a)),
            _ => None,
        }
    }

    fn mcp_set_pcb_text_style(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let target = a
            .get("target")
            .and_then(Value::as_str)
            .ok_or("'target' (text:N or fp:<designator>:designator) is required")?;
        let style = a.get("style").ok_or("'style' (an object) is required")?;
        let target = target.to_string();
        self.mcp_edit_pcb(id, |pcb| {
            let sel = resolve_target(pcb, &target)?;
            let current = text_style::style_of(pcb, sel).flatten();
            let (new, height) = merged(current, sel, style)?;
            if let (PcbSel::Text(i), Some(h)) = (sel, height) {
                pcb.texts[i].height = Nm::from_mm_f32(h);
            }
            if let Some(slot) = text_style::style_slot(pcb, sel) {
                *slot = Some(new.clone());
            }
            Ok(json!({"target": target, "style": new}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_style_keeps_what_it_does_not_name() {
        let cur = TextStyle {
            align: crate::model::TbAlign::Right,
            bold: true,
            ..TextStyle::default()
        };
        let (s, h) = merged(Some(cur), PcbSel::FpDesignator(0), &json!({"valign": "Top", "color": [1, 2, 3, 255]})).expect("merges");
        assert_eq!(s.align, crate::model::TbAlign::Right);
        assert_eq!(s.valign, crate::model::TbVAlign::Top);
        assert!(s.bold);
        assert_eq!(s.color, Some([1, 2, 3, 255]));
        assert!(h.is_none());
    }

    #[test]
    fn a_new_style_starts_from_the_anchor_the_text_has_as_drawn() {
        let (s, _) = merged(None, PcbSel::Text(0), &json!({"font": "Mono"})).expect("merges");
        assert_eq!((s.align, s.valign), (crate::model::TbAlign::Center, crate::model::TbVAlign::Middle));
        assert_eq!(s.font, "Mono");
        let (d, _) = merged(None, PcbSel::FpDesignator(0), &json!({"italic": true})).expect("merges");
        assert_eq!((d.align, d.valign), (crate::model::TbAlign::Center, crate::model::TbVAlign::Bottom));
    }

    #[test]
    fn a_string_takes_its_size_as_height_and_bad_keys_are_refused() {
        let (s, h) = merged(None, PcbSel::Text(0), &json!({"size": 2.5})).expect("merges");
        assert_eq!(h, Some(2.5));
        assert!(s.size.is_none());
        assert!(merged(None, PcbSel::Text(0), &json!({"colour": "red"})).is_err());
        assert!(
            merged(None, PcbSel::Text(0), &json!({"align": "Middle"})).is_err(),
            "Middle is not a horizontal anchor"
        );
    }
}
