use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(crate) const MANAGER_DIR_NAME: &str = "LMManager";

/// 当前用户“文档”文件夹下的 LMManager 目录路径（不负责创建）。
pub fn manager_directory() -> Option<PathBuf> {
    documents_directory().map(|documents| documents.join(MANAGER_DIR_NAME))
}

/// LMManager 下的某个文件路径。
pub fn manager_file(name: &str) -> Option<PathBuf> {
    manager_directory().map(|directory| directory.join(name))
}

/// 创建 LMManager 目录并返回路径。
pub fn ensure_manager_dir() -> Result<PathBuf, String> {
    let documents = documents_directory().ok_or_else(|| "无法定位用户文档文件夹。".to_owned())?;
    let base = documents.join(MANAGER_DIR_NAME);
    fs::create_dir_all(&base).map_err(|error| format!("无法创建 LMManager 文件夹：{error}"))?;
    Ok(base)
}

/// 已下载模组的保存目录：`文档\LMManager\Downloads`。
pub fn ensure_downloads_dir() -> Result<PathBuf, String> {
    let directory = ensure_manager_dir()?.join("Downloads");
    fs::create_dir_all(&directory)
        .map_err(|error| format!("无法创建 Downloads 文件夹：{error}"))?;
    Ok(directory)
}

/// 迁移旧版本保存在应用配置目录中的游戏路径和 Nexus API Key。
pub fn migrate_legacy_files() {
    let Some(legacy) = legacy_directory() else {
        return;
    };
    if !legacy.is_dir() {
        return;
    }
    let Ok(manager) = ensure_manager_dir() else {
        return;
    };
    migrate_files_between(&legacy, &manager);
}

fn migrate_files_between(legacy: &Path, manager: &Path) {
    for name in ["game_path.txt", "nexus_api_key.txt"] {
        let source = legacy.join(name);
        let target = manager.join(name);
        if !source.is_file() || target.exists() {
            continue;
        }
        if fs::copy(&source, &target).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o600));
            }
            let _ = fs::remove_file(&source);
        }
    }
    // 只有旧目录已经为空时才会删除，避免误删其他文件。
    let _ = fs::remove_dir(legacy);
}

#[cfg(target_os = "windows")]
fn documents_directory() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};

    let mut raw: *mut u16 = std::ptr::null_mut();
    // SAFETY: `raw` is writable and receives a CoTaskMem-allocated NUL-terminated UTF-16 path.
    let result =
        unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut raw) };
    if result >= 0 && !raw.is_null() {
        let mut len = 0usize;
        // SAFETY: the API guarantees a NUL-terminated string at `raw`.
        unsafe {
            while *raw.add(len) != 0 {
                len += 1;
            }
        }
        // SAFETY: `raw` is valid for `len` UTF-16 code units until CoTaskMemFree below.
        let path = OsString::from_wide(unsafe { std::slice::from_raw_parts(raw, len) });
        // SAFETY: `raw` came from SHGetKnownFolderPath and must be freed with CoTaskMemFree.
        unsafe { CoTaskMemFree(raw.cast()) };
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("Documents"))
}

#[cfg(target_os = "linux")]
fn documents_directory() -> Option<PathBuf> {
    if let Some(documents) = env::var_os("XDG_DOCUMENTS_DIR").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(documents));
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents"))
}

#[cfg(target_os = "macos")]
fn documents_directory() -> Option<PathBuf> {
    env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents"))
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn documents_directory() -> Option<PathBuf> {
    env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents"))
}

/// 旧版本的应用配置目录（迁移用）。
#[cfg(target_os = "windows")]
fn legacy_directory() -> Option<PathBuf> {
    let base = env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join("AppData").join("Roaming"))
        })?;
    Some(base.join("LMM"))
}

#[cfg(target_os = "linux")]
fn legacy_directory() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("LMM"))
}

#[cfg(target_os = "macos")]
fn legacy_directory() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    Some(home.join("Library").join("Application Support").join("LMM"))
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn legacy_directory() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let path = env::temp_dir().join(format!(
                "lmm-config-test-{}-{label}-{nonce}-{}",
                std::process::id(),
                NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn legacy_game_path_and_api_key_are_moved_into_manager_directory() {
        let temp = TempDir::new("migration");
        let legacy = temp.0.join("old-LMM");
        let manager = temp.0.join("LMManager");
        fs::create_dir_all(&legacy).expect("create legacy dir");
        fs::create_dir_all(&manager).expect("create manager dir");
        fs::write(
            legacy.join("game_path.txt"),
            "E:\\SteamLibrary\\Stardew Valley\n",
        )
        .expect("write old game path");
        fs::write(legacy.join("nexus_api_key.txt"), "legacy-secret\n").expect("write old api key");

        migrate_files_between(&legacy, &manager);

        assert_eq!(
            fs::read_to_string(manager.join("game_path.txt")).expect("read migrated path"),
            "E:\\SteamLibrary\\Stardew Valley\n"
        );
        assert_eq!(
            fs::read_to_string(manager.join("nexus_api_key.txt")).expect("read migrated key"),
            "legacy-secret\n"
        );
        assert!(!legacy.join("game_path.txt").exists());
        assert!(!legacy.join("nexus_api_key.txt").exists());
        assert!(!legacy.exists());
    }

    #[test]
    fn migration_does_not_overwrite_existing_manager_files() {
        let temp = TempDir::new("migration-existing");
        let legacy = temp.0.join("old-LMM");
        let manager = temp.0.join("LMManager");
        fs::create_dir_all(&legacy).expect("create legacy dir");
        fs::create_dir_all(&manager).expect("create manager dir");
        fs::write(legacy.join("nexus_api_key.txt"), "old-key").expect("write old key");
        fs::write(manager.join("nexus_api_key.txt"), "new-key").expect("write new key");

        migrate_files_between(&legacy, &manager);

        assert_eq!(
            fs::read_to_string(manager.join("nexus_api_key.txt")).expect("read new key"),
            "new-key"
        );
        assert!(legacy.join("nexus_api_key.txt").is_file());
        assert!(legacy.exists());
    }
}
