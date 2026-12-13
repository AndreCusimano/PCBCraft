//! Windows (MSVC): puts `assets/pcbcraft.ico` into `pcbcraft.exe` as its icon, so Explorer, the taskbar and the
//! Start menu show it. The resource file is written here from the .ico (no resource compiler needed, so a
//! cross build from macOS or Linux works too) and passed to the linker, which takes .res files directly.

use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() {
    println!("cargo:rerun-if-changed=assets/pcbcraft.ico");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" || env != "msvc" {
        return;
    }
    let ico = std::fs::read("assets/pcbcraft.ico").expect("assets/pcbcraft.ico");
    let res = res_from_ico(&ico).expect("assets/pcbcraft.ico is not a valid .ico file");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("pcbcraft-icon.res");
    std::fs::write(&out, res).expect("write the icon resource");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// One resource of a .res file: header (numeric type and name) then the data, padded to 4 bytes.
fn push_resource(res: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    for w in [0xFFFF, kind, 0xFFFF, name] {
        res.extend_from_slice(&u16::to_le_bytes(w));
    }
    res.extend_from_slice(&0u32.to_le_bytes()); // data version
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&0x0409u16.to_le_bytes()); // language: en-US
    res.extend_from_slice(&0u32.to_le_bytes()); // version
    res.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    res.extend_from_slice(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}

/// The .res bytes for an .ico: one RT_ICON per image (ids 1..n) and the RT_GROUP_ICON 1 that lists them.
fn res_from_ico(ico: &[u8]) -> Option<Vec<u8>> {
    if u16_at(ico, 0)? != 0 || u16_at(ico, 2)? != 1 {
        return None;
    }
    let count = u16_at(ico, 4)?;
    let mut res = Vec::new();
    push_resource(&mut res, 0, 0, 0, &[]); // the empty first entry every .res starts with
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&count.to_le_bytes());
    for n in 0..count {
        let e = 6 + 16 * n as usize;
        let size = u32_at(ico, e + 8)? as usize;
        let offset = u32_at(ico, e + 12)? as usize;
        let image = ico.get(offset..offset + size)?;
        let id = n + 1;
        push_resource(&mut res, RT_ICON, id, 0x1010, image);
        group.extend_from_slice(ico.get(e..e + 12)?); // width, height, colours, reserved, planes, bit count, size
        group.extend_from_slice(&id.to_le_bytes());
    }
    push_resource(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    Some(res)
}
