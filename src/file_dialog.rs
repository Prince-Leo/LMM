use std::path::{Path, PathBuf};

/// 打开系统文件选择窗口，选择一个 ZIP 压缩包。
#[cfg(target_os = "windows")]
pub(crate) fn pick_zip_file(
    initial_dir: &Path,
    title: &str,
    filter_label: &str,
) -> Result<Option<PathBuf>, String> {
    let filter_text = format!("{filter_label} (*.zip)\0*.zip\0所有文件 (*.*)\0*.*\0\0");
    pick_file(initial_dir, title, &filter_text)
}

/// 打开系统文件选择窗口，选择一张可作为替换内容的图片。
#[cfg(target_os = "windows")]
pub(crate) fn pick_image_file(initial_dir: &Path, title: &str) -> Result<Option<PathBuf>, String> {
    pick_file(
        initial_dir,
        title,
        "图片文件 (*.png;*.jpg;*.jpeg;*.webp)\0*.png;*.jpg;*.jpeg;*.webp\0所有文件 (*.*)\0*.*\0\0",
    )
}

#[cfg(target_os = "windows")]
fn pick_file(
    initial_dir: &Path,
    title: &str,
    filter_text: &str,
) -> Result<Option<PathBuf>, String> {
    use std::{
        ffi::OsString,
        mem::size_of,
        os::windows::ffi::{OsStrExt, OsStringExt},
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let mut file_buffer = vec![0u16; 32_768];
    let filter: Vec<u16> = filter_text.encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let initial: Vec<u16> = initial_dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        // SAFETY: GetForegroundWindow returns the current foreground window handle or null.
        hwndOwner: unsafe { GetForegroundWindow() },
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file_buffer.as_mut_ptr(),
        nMaxFile: file_buffer.len() as u32,
        lpstrInitialDir: initial.as_ptr(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: All pointers in `dialog` reference buffers that outlive this call.
    let accepted = unsafe { GetOpenFileNameW(&mut dialog) };
    if accepted == 0 {
        return Ok(None);
    }
    let length = file_buffer
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(file_buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(
        &file_buffer[..length],
    ))))
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn pick_zip_file(
    _initial_dir: &Path,
    _title: &str,
    _filter_label: &str,
) -> Result<Option<PathBuf>, String> {
    Err("当前平台不支持系统文件选择窗口。".to_owned())
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn pick_image_file(
    _initial_dir: &Path,
    _title: &str,
) -> Result<Option<PathBuf>, String> {
    Err("当前平台不支持系统文件选择窗口。".to_owned())
}
