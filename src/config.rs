use std::{env, path::PathBuf};

/// 当前用户的应用配置目录（`.../LMM`）。
#[cfg(target_os = "windows")]
pub fn directory() -> Option<PathBuf> {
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
pub fn directory() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("LMM"))
}

#[cfg(target_os = "macos")]
pub fn directory() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    Some(home.join("Library").join("Application Support").join("LMM"))
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn directory() -> Option<PathBuf> {
    None
}
