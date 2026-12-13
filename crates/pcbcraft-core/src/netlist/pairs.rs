//! Differential pairs by net name. Two nets pair when their names end in a known suffix pair and their
//! stems (the name without the suffix, trailing `_` removed) are equal, ignoring case:
//! `USB_P`/`USB_N`, `USB_P`/`USB_M`, `USB+`/`USB-`, `USBP`/`USBN` and `USB_DP`/`USB_DM` all pair as "USB".
//! Names pair within one suffix family (`_P`/`_N`/`_M`, `+`/`-`, `P`/`N`, `DP`/`DM`), so two pairs with the same stem
//! in different spellings (USB+/USB- and USB_DP/USB_DM, on the two sides of an ESD part) are two pairs; their names are
//! told apart by the names' common start (USB and USB_D). A stem that has more than one positive or more than one
//! negative name of one family is ambiguous: none of those pair.
use std::collections::BTreeMap;

/// Positive-side suffixes (upper case, matched case-insensitively).
const POS: [&str; 4] = ["_P", "+", "P", "DP"];
/// Negative-side suffixes.
const NEG: [&str; 5] = ["_N", "_M", "-", "N", "DM"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Pos,
    Neg,
}

/// The stem and role of a net name, from its longest matching suffix. None when no suffix matches or the
/// stem is empty.
fn parse(name: &str) -> Option<(String, Role)> {
    parse_family(name).map(|(stem, role, _)| (stem, role))
}

/// The suffix family of a suffix: the spellings that pair with each other.
fn family(suf: &str) -> u8 {
    match suf {
        "_P" | "_N" | "_M" => 0,
        "+" | "-" => 1,
        "P" | "N" => 2,
        _ => 3,
    }
}

/// `parse` with the suffix family of the name.
fn parse_family(name: &str) -> Option<(String, Role, u8)> {
    let upper = name.to_ascii_uppercase();
    let mut best: Option<(&str, Role)> = None;
    for (list, role) in [(&POS[..], Role::Pos), (&NEG[..], Role::Neg)] {
        for suf in list {
            if upper.ends_with(suf) && best.is_none_or(|(b, _)| suf.len() > b.len()) {
                best = Some((suf, role));
            }
        }
    }
    let (suf, role) = best?;
    let stem = name[..name.len() - suf.len()].trim_end_matches('_');
    (!stem.is_empty()).then(|| (stem.to_string(), role, family(suf)))
}

/// The common start of two names (case ignored, the first name's case kept), without a trailing `_`.
fn common_start(a: &str, b: &str) -> String {
    let n = a.chars().zip(b.chars()).take_while(|(x, y)| x.eq_ignore_ascii_case(y)).count();
    a.chars().take(n).collect::<String>().trim_end_matches('_').to_string()
}

/// The partner suffixes of a suffix (upper case): the names a net ending in `suf` pairs with in the usual spelling.
fn partner_suffixes(suf: &str) -> &'static [&'static str] {
    match suf {
        "_P" => &["_N", "_M"],
        "+" => &["-"],
        "P" => &["N"],
        "DP" => &["DM"],
        "_N" | "_M" => &["_P"],
        "-" => &["+"],
        "N" => &["P"],
        "DM" => &["DP"],
        _ => &[],
    }
}

/// The pair side of a net name: (stem, true for the positive side, the partner names to expect). The partner names
/// keep the name's prefix and the case of its suffix: USB_P expects USB_N and USB_M, D+ expects D-, usb_dm expects
/// usb_dp. None when the name has no pair suffix (or no stem); `pair_nets` pairs the same names.
pub fn partner_names(name: &str) -> Option<(String, bool, Vec<String>)> {
    let (stem, role) = parse(name)?;
    let upper = name.to_ascii_uppercase();
    let suf = POS.iter().chain(NEG.iter()).filter(|s| upper.ends_with(*s)).max_by_key(|s| s.len())?;
    let head = &name[..name.len() - suf.len()];
    let lower = name[name.len() - suf.len()..].chars().any(|c| c.is_ascii_lowercase());
    let expected = partner_suffixes(suf)
        .iter()
        .map(|p| format!("{head}{}", if lower { p.to_ascii_lowercase() } else { p.to_string() }))
        .collect();
    Some((stem, role == Role::Pos, expected))
}

/// Pairs the net names. Returns the pairs as (stem, positive name, negative name), sorted by stem, and the
/// names that pair with nothing (no partner, an ambiguous stem, or no suffix at all), in their input order.
/// The stem keeps the case of the positive name.
pub fn pair_nets(names: &[String]) -> (Vec<(String, String, String)>, Vec<String>) {
    // (Stem in lower case, suffix family) -> (display stem, positive names, negative names).
    let mut stems: BTreeMap<(String, u8), (String, Vec<&String>, Vec<&String>)> = BTreeMap::new();
    let mut parsed: Vec<Option<(String, u8)>> = Vec::with_capacity(names.len());
    for n in names {
        match parse_family(n) {
            Some((stem, role, fam)) => {
                let key = (stem.to_ascii_lowercase(), fam);
                let slot = stems.entry(key.clone()).or_insert_with(|| (stem.clone(), vec![], vec![]));
                match role {
                    Role::Pos => slot.1.push(n),
                    Role::Neg => slot.2.push(n),
                }
                parsed.push(Some(key));
            }
            None => parsed.push(None),
        }
    }

    let mut pairs = vec![];
    let mut paired: Vec<&String> = vec![];
    for (stem, pos, neg) in stems.values() {
        if let ([p], [m]) = (pos.as_slice(), neg.as_slice()) {
            pairs.push((stem.clone(), (*p).clone(), (*m).clone()));
            paired.push(p);
            paired.push(m);
        }
    }
    // Pairs of one stem in several spellings: each is named by the common start of its two names (USB+/USB- is USB,
    // USB_DP/USB_DM is USB_D); a name still taken gets a number.
    let stem_of = |p: &(String, String, String)| p.0.to_ascii_lowercase();
    let shared: Vec<bool> = pairs.iter().map(|p| pairs.iter().filter(|q| stem_of(q) == stem_of(p)).count() > 1).collect();
    for (p, shared) in pairs.iter_mut().zip(shared) {
        if shared {
            let start = common_start(&p.1, &p.2);
            if !start.is_empty() {
                p.0 = start;
            }
        }
    }
    for i in 0..pairs.len() {
        let mut k = 2;
        while pairs[..i].iter().any(|q| q.0.eq_ignore_ascii_case(&pairs[i].0)) {
            let base = pairs[i].0.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').to_string();
            pairs[i].0 = format!("{base}_{k}");
            k += 1;
        }
    }
    pairs.sort_by_key(|p| p.0.to_ascii_lowercase());
    let unpaired = names.iter().filter(|n| !paired.contains(n)).cloned().collect();
    (pairs, unpaired)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn pair(v: &[&str]) -> Vec<(String, String, String)> {
        pair_nets(&names(v)).0
    }

    fn p(stem: &str, a: &str, b: &str) -> (String, String, String) {
        (stem.into(), a.into(), b.into())
    }

    #[test]
    fn underscore_p_and_n() {
        assert_eq!(pair(&["USB_P", "USB_N"]), vec![p("USB", "USB_P", "USB_N")]);
    }

    #[test]
    fn underscore_p_and_m() {
        assert_eq!(pair(&["USB_P", "USB_M"]), vec![p("USB", "USB_P", "USB_M")]);
    }

    #[test]
    fn plus_and_minus() {
        assert_eq!(pair(&["CLK+", "CLK-"]), vec![p("CLK", "CLK+", "CLK-")]);
    }

    #[test]
    fn trailing_p_and_n() {
        assert_eq!(pair(&["USBP", "USBN"]), vec![p("USB", "USBP", "USBN")]);
    }

    #[test]
    fn dp_and_dm() {
        assert_eq!(pair(&["USB_DP", "USB_DM"]), vec![p("USB", "USB_DP", "USB_DM")]);
        assert_eq!(pair(&["USBDP", "USBDM"]), vec![p("USB", "USBDP", "USBDM")]);
    }

    #[test]
    fn mixed_case_matches_and_the_positive_case_is_kept() {
        assert_eq!(pair(&["usb_p", "USB_m"]), vec![p("usb", "usb_p", "USB_m")]);
        assert_eq!(pair(&["Usb_Dp", "usb_dm"]), vec![p("Usb", "Usb_Dp", "usb_dm")]);
    }

    #[test]
    fn stems_must_match() {
        let (pairs, unpaired) = pair_nets(&names(&["USB_P", "HDMI_N"]));
        assert!(pairs.is_empty());
        assert_eq!(unpaired, names(&["USB_P", "HDMI_N"]));
    }

    #[test]
    fn a_single_net_is_unpaired() {
        let (pairs, unpaired) = pair_nets(&names(&["USB_P", "GND"]));
        assert!(pairs.is_empty());
        assert_eq!(unpaired, names(&["USB_P", "GND"]));
    }

    #[test]
    fn two_positives_for_one_stem_are_ambiguous() {
        let (pairs, unpaired) = pair_nets(&names(&["USB_P", "USB_P", "USB_N"]));
        assert!(pairs.is_empty(), "no pair when the stem has two positives of one spelling");
        assert_eq!(unpaired.len(), 3);
    }

    #[test]
    fn a_positive_of_another_spelling_does_not_spoil_a_pair() {
        let (pairs, unpaired) = pair_nets(&names(&["USB_P", "USBP", "USB_N"]));
        assert_eq!(pairs, vec![p("USB", "USB_P", "USB_N")]);
        assert_eq!(unpaired, names(&["USBP"]));
    }

    /// The user's USB: USB_DP/USB_DM from the connector, USB+/USB- after the ESD part, every net marked.
    #[test]
    fn two_spellings_of_one_stem_make_two_pairs_with_distinct_names() {
        let (pairs, unpaired) = pair_nets(&names(&["USB-", "USB+", "USB_DM", "USB_DP"]));
        assert_eq!(pairs, vec![p("USB", "USB+", "USB-"), p("USB_D", "USB_DP", "USB_DM")]);
        assert!(unpaired.is_empty());
        let (pairs, _) = pair_nets(&names(&["USB_P", "USB_N", "USB+", "USB-"]));
        assert_eq!(pairs.len(), 2);
        assert_ne!(pairs[0].0.to_ascii_lowercase(), pairs[1].0.to_ascii_lowercase(), "{pairs:?}");
    }

    #[test]
    fn two_negatives_for_one_stem_are_ambiguous() {
        let (pairs, unpaired) = pair_nets(&names(&["USB_P", "USB_N", "USB_M"]));
        assert!(pairs.is_empty());
        assert_eq!(unpaired, names(&["USB_P", "USB_N", "USB_M"]));
    }

    #[test]
    fn a_name_without_a_suffix_or_stem_is_unpaired() {
        let (pairs, unpaired) = pair_nets(&names(&["GND", "_P", "+", "-"]));
        assert!(pairs.is_empty());
        assert_eq!(unpaired, names(&["GND", "_P", "+", "-"]));
    }

    #[test]
    fn several_pairs_come_sorted_by_stem_and_leftovers_keep_their_order() {
        let (pairs, unpaired) = pair_nets(&names(&["ETH_TX_P", "ETH_TX_N", "CAN_H", "ETH_RX+", "ETH_RX-", "VCC", "CAN_L"]));
        assert_eq!(pairs, vec![p("ETH_RX", "ETH_RX+", "ETH_RX-"), p("ETH_TX", "ETH_TX_P", "ETH_TX_N")]);
        assert_eq!(unpaired, names(&["CAN_H", "VCC", "CAN_L"]));
    }

    #[test]
    fn the_longest_suffix_wins() {
        // "_DP" ends in "P" too; the DP rule gives the stem USB, not USB_D.
        assert_eq!(pair(&["USB_DP", "USB_DM"])[0].0, "USB");
        assert_eq!(pair(&["DATA_P", "DATA_N"])[0].0, "DATA");
    }

    #[test]
    fn the_expected_partner_names_follow_the_suffix() {
        let ex = |n: &str| partner_names(n).map(|(s, p, e)| (s, p, e.join("/")));
        assert_eq!(ex("USB_P"), Some(("USB".into(), true, "USB_N/USB_M".into())));
        assert_eq!(ex("USB_M"), Some(("USB".into(), false, "USB_P".into())));
        assert_eq!(ex("D+"), Some(("D".into(), true, "D-".into())));
        assert_eq!(ex("D-"), Some(("D".into(), false, "D+".into())));
        assert_eq!(ex("USB_DP"), Some(("USB".into(), true, "USB_DM".into())));
        assert_eq!(ex("usb_dm"), Some(("usb".into(), false, "usb_dp".into())));
        assert_eq!(ex("CLKP"), Some(("CLK".into(), true, "CLKN".into())));
        assert_eq!(ex("GND"), None);
        // Each expected name pairs with the name.
        for n in ["USB_P", "D+", "USB_DM", "CLKN"] {
            for e in partner_names(n).unwrap().2 {
                assert_eq!(pair_nets(&names(&[n, &e])).0.len(), 1, "{n} with {e}");
            }
        }
    }

    #[test]
    fn no_names_no_pairs() {
        let (pairs, unpaired) = pair_nets(&[]);
        assert!(pairs.is_empty() && unpaired.is_empty());
    }

    #[test]
    fn a_name_pairs_in_one_role_only() {
        // "AB_P_N" is a negative of stem "AB_P", not a second negative of "AB".
        let (pairs, unpaired) = pair_nets(&names(&["AB_P", "AB_N", "AB_P_N"]));
        assert_eq!(pairs, vec![p("AB", "AB_P", "AB_N")]);
        assert_eq!(unpaired, names(&["AB_P_N"]));
    }
}
