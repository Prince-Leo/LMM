use std::{env, error::Error, fs, path::PathBuf};

use win_resource_builder::{
    manifest::Manifest,
    resource::ResourceFile,
    version_info::{Version, VersionInfo},
};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=assets/LMM.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    let version_text = env::var("CARGO_PKG_VERSION")?;
    let parts = version_text
        .split('.')
        .map(str::parse::<u16>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("invalid CARGO_PKG_VERSION {version_text}: {error}"))?;
    if !(3..=4).contains(&parts.len()) {
        return Err(format!("expected three or four version parts, got {version_text}").into());
    }
    let mut numbers = [0u16; 4];
    numbers[..parts.len()].copy_from_slice(&parts);

    let mut resources = ResourceFile::new();
    resources.insert_manifest(&Manifest::standard().create()?)?;
    let version = VersionInfo::options()
        .file_description("LMM - Stardew Valley Mod Manager")
        .company_name("LMM")
        .legal_copyright("Copyright (c) 2026 LMM")
        .create(
            "LMM",
            "LMM.exe",
            Version::new(numbers[0], numbers[1], numbers[2], numbers[3]),
        )?;
    resources.insert_version_info(&version)?;

    let mut resource_data = resources.to_res();
    replace_version_strings(&mut resource_data, &version_text)
        .map_err(|error| format!("failed to set version resource strings: {error}"))?;
    let icon = fs::read("assets/LMM.ico")?;
    append_icon_resources(&mut resource_data, &icon)?;

    let output = PathBuf::from(env::var("OUT_DIR")?).join("LMM.resources.res");
    fs::write(&output, resource_data)?;
    println!("cargo:rustc-link-arg-bins={}", output.display());
    Ok(())
}

/// `win-resource-builder` 默认把字符串版本写成 `x.y.z.0`；这里把 FileVersion/ProductVersion
/// 字符串精确改成 Cargo 的三段版本号，同时保留四段数值版本供安装程序比较。
fn replace_version_strings(resource_file: &mut Vec<u8>, version_text: &str) -> Result<(), String> {
    const RT_VERSION: u16 = 16;
    let mut offset = 0usize;
    while offset + 32 <= resource_file.len() {
        let header_size = usize::try_from(read_u32(resource_file, offset + 4)?)
            .map_err(|_| "header size overflow".to_owned())?;
        let data_size = usize::try_from(read_u32(resource_file, offset)?)
            .map_err(|_| "data size overflow".to_owned())?;
        if header_size < 32 {
            return Err(".res header size is smaller than 32 bytes".to_owned());
        }
        let data_start = offset + header_size;
        let data_end = data_start
            .checked_add(data_size)
            .ok_or(".res data range overflow")?;
        if data_end > resource_file.len() {
            return Err(".res data extends past end of file".to_owned());
        }

        let is_ordinal_type = read_u16(resource_file, offset + 8)? == 0xFFFF;
        if is_ordinal_type && read_u16(resource_file, offset + 10)? == RT_VERSION {
            let new_root =
                rewrite_version_node(&resource_file[data_start..data_end], version_text)?;
            let old_next = align4(data_end).min(resource_file.len());
            let mut rebuilt = Vec::with_capacity(resource_file.len());
            rebuilt.extend_from_slice(&resource_file[..data_start]);
            rebuilt.extend_from_slice(&new_root);
            rebuilt.resize(align4(rebuilt.len()), 0);
            rebuilt.extend_from_slice(&resource_file[old_next..]);
            let new_size = u32::try_from(new_root.len())
                .map_err(|_| "version resource too large".to_owned())?;
            rebuilt[offset..offset + 4].copy_from_slice(&new_size.to_le_bytes());
            *resource_file = rebuilt;
            return Ok(());
        }
        offset = align4(data_end);
    }
    Err("RT_VERSION resource not found in .res output".to_owned())
}

fn rewrite_version_node(input: &[u8], version_text: &str) -> Result<Vec<u8>, String> {
    let length = usize::from(read_u16(input, 0)?);
    if length < 6 || length > input.len() {
        return Err("invalid VS_VERSIONINFO node length".to_owned());
    }
    let value_length = read_u16(input, 2)?;
    let kind = read_u16(input, 4)?;

    let mut cursor = 6usize;
    let mut key_units = Vec::new();
    loop {
        if cursor + 2 > length {
            return Err("unterminated version resource key".to_owned());
        }
        let unit = read_u16(input, cursor)?;
        cursor += 2;
        if unit == 0 {
            break;
        }
        key_units.push(unit);
    }
    let key = String::from_utf16(&key_units).map_err(|error| error.to_string())?;
    let value_start = align4(cursor);
    let value_size = if kind == 1 {
        usize::from(value_length) * 2
    } else {
        usize::from(value_length)
    };
    let value_end = value_start + value_size;
    if value_end > length {
        return Err("version resource value exceeds node length".to_owned());
    }

    if kind == 1 && matches!(key.as_str(), "FileVersion" | "ProductVersion") {
        let mut output = input[..value_start].to_vec();
        let units: Vec<u16> = version_text
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let unit_count =
            u16::try_from(units.len()).map_err(|_| "version string too long".to_owned())?;
        put_u16(&mut output, 2, unit_count)?;
        for unit in units {
            output.extend_from_slice(&unit.to_le_bytes());
        }
        let node_length =
            u16::try_from(output.len()).map_err(|_| "version node too long".to_owned())?;
        put_u16(&mut output, 0, node_length)?;
        return Ok(output);
    }

    let mut output = input[..value_end].to_vec();
    let mut child_offset = align4(value_end);
    while child_offset + 6 <= length {
        let child_length = usize::from(read_u16(input, child_offset)?);
        if child_length == 0 {
            break;
        }
        if child_length < 6 || child_offset + child_length > length {
            return Err("invalid child node length in version resource".to_owned());
        }
        output.resize(align4(output.len()), 0);
        let child_end = (child_offset + align4(child_length)).min(input.len());
        let child = rewrite_version_node(&input[child_offset..child_end], version_text)?;
        output.extend_from_slice(&child);
        child_offset += align4(child_length);
    }
    let node_length =
        u16::try_from(output.len()).map_err(|_| "version node too long".to_owned())?;
    put_u16(&mut output, 0, node_length)?;
    Ok(output)
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "truncated u32 field".to_owned())?;
    Ok(u32::from_le_bytes(
        slice
            .try_into()
            .map_err(|_| "invalid u32 slice".to_owned())?,
    ))
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "truncated u16 field".to_owned())?;
    Ok(u16::from_le_bytes(
        slice
            .try_into()
            .map_err(|_| "invalid u16 slice".to_owned())?,
    ))
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) -> Result<(), String> {
    let target = bytes
        .get_mut(offset..offset + 2)
        .ok_or_else(|| "truncated u16 target".to_owned())?;
    target.copy_from_slice(&value.to_le_bytes());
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
