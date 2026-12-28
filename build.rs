use std::{env, error::Error, fs, path::PathBuf};

use win_resource_builder::{
    manifest::Manifest,
    resource::ResourceFile,
    version_info::{Version, VersionInfo},
};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=assets/LMM.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    let mut resources = ResourceFile::new();
    resources.insert_manifest(&Manifest::standard().create()?)?;
    let version = VersionInfo::options()
        .file_description("LMM - Stardew Valley Mod Manager")
        .company_name("LMM")
        .legal_copyright("Copyright (c) 2026 LMM")
        .create("LMM", "LMM.exe", Version::new(1, 0, 0, 0))?;
    resources.insert_version_info(&version)?;

    let mut resource_data = resources.to_res();
    let icon = fs::read("assets/LMM.ico")?;
    append_icon_resources(&mut resource_data, &icon)?;

    let output = PathBuf::from(env::var("OUT_DIR")?).join("LMM.resources.res");
    fs::write(&output, resource_data)?;
    println!("cargo:rustc-link-arg-bins={}", output.display());
    Ok(())
}

fn append_icon_resources(target: &mut Vec<u8>, icon: &[u8]) -> Result<(), String> {
    if le_u16(icon, 0) != Some(0) || le_u16(icon, 2) != Some(1) {
        return Err("assets/LMM.ico is not a valid ICO file".to_owned());
    }
    let count = usize::from(le_u16(icon, 4).ok_or("ICO header is truncated")?);
    if count == 0 {
        return Err("assets/LMM.ico contains no images".to_owned());
    }

    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for index in 0..count {
        let entry_start = 6 + index * 16;
        let entry = icon
            .get(entry_start..entry_start + 16)
            .ok_or("ICO directory is truncated")?;
        let width = entry[0];
        let height = entry[1];
        let planes = le_u16(entry, 4).ok_or("ICO planes are missing")?;
        let bit_count = le_u16(entry, 6).ok_or("ICO bit count is missing")?;
        let length = le_u32(entry, 8).ok_or("ICO image size is missing")?;
        let offset = le_u32(entry, 12).ok_or("ICO image offset is missing")?;
        let image_start = offset as usize;
        let image_end = image_start
            .checked_add(length as usize)
            .ok_or("ICO image range overflows")?;
        let image = icon
            .get(image_start..image_end)
            .ok_or("ICO image data is truncated")?;
        let image_id = u16::try_from(index + 1).map_err(|_| "ICO has too many images")?;

        group.extend_from_slice(&[width, height, 0, 0]);
        group.extend_from_slice(&planes.to_le_bytes());
        group.extend_from_slice(&bit_count.to_le_bytes());
        group.extend_from_slice(&length.to_le_bytes());
        group.extend_from_slice(&image_id.to_le_bytes());

        append_resource(target, 3, image_id, 0x1010, image)?;
    }
    append_resource(target, 14, 1, 0x1030, &group)?;
    Ok(())
}

fn append_resource(
    target: &mut Vec<u8>,
    resource_type: u16,
    name: u16,
    flags: u16,
    payload: &[u8],
) -> Result<(), String> {
    let size = u32::try_from(payload.len()).map_err(|_| "resource is too large")?;
    target.extend_from_slice(&size.to_le_bytes());
    target.extend_from_slice(&32u32.to_le_bytes());
    target.extend_from_slice(&0xFFFFu16.to_le_bytes());
    target.extend_from_slice(&resource_type.to_le_bytes());
    target.extend_from_slice(&0xFFFFu16.to_le_bytes());
    target.extend_from_slice(&name.to_le_bytes());
    target.extend_from_slice(&0u32.to_le_bytes());
    target.extend_from_slice(&flags.to_le_bytes());
    target.extend_from_slice(&0u16.to_le_bytes());
    target.extend_from_slice(&0u32.to_le_bytes());
    target.extend_from_slice(&0u32.to_le_bytes());
    target.extend_from_slice(payload);
    while target.len() % 4 != 0 {
        target.push(0);
    }
    Ok(())
}

fn le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
