use std::{
    env,
    fs::{self, File, OpenOptions, TryLockError},
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use url::Url;

const STARDEW_DOMAIN: &str = "stardewvalley";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxmLink {
    pub mod_id: u64,
    pub file_id: u64,
    pub key: Option<String>,
    pub expires: Option<u64>,
}

impl NxmLink {
    /// 解析 `nxm://stardewvalley/mods/<mod>/files/<file>?key=...&expires=...`。
    pub fn parse(raw: &str) -> Result<Self, String> {
        let url = Url::parse(raw.trim()).map_err(|_| "NXM 链接格式无效。".to_owned())?;
        if !url.scheme().eq_ignore_ascii_case("nxm") {
            return Err("该链接不是 nxm:// 链接。".to_owned());
        }
        let game = url
            .host_str()
            .ok_or_else(|| "NXM 链接缺少游戏标识。".to_owned())?;
        if !game.eq_ignore_ascii_case(STARDEW_DOMAIN) {
            return Err(format!(
                "该 NXM 链接属于游戏“{game}”，LMM 目前只支持星露谷。"
            ));
        }
        let segments: Vec<&str> = url
            .path_segments()
            .map(|segments| segments.filter(|part| !part.is_empty()).collect())
            .unwrap_or_default();
        if segments.len() != 4 || segments[0] != "mods" || segments[2] != "files" {
            return Err("NXM 链接缺少模组或文件编号。".to_owned());
        }
        let mod_id = parse_positive_id(segments[1], "模组")?;
        let file_id = parse_positive_id(segments[3], "文件")?;
        let mut key = None;
        let mut expires = None;
        for (name, value) in url.query_pairs() {
            match name.as_ref() {
                "key" if !value.trim().is_empty() => key = Some(value.into_owned()),
                "expires" => expires = value.parse::<u64>().ok().filter(|value| *value > 0),
                _ => {}
            }
        }
        if key.is_some() != expires.is_some() {
            return Err(
                "NXM 链接缺少有效的下载授权参数，请回到 Nexus 文件页重新点击“Mod manager download”。"
                    .to_owned(),
            );
        }
        Ok(Self {
            mod_id,
            file_id,
            key,
            expires,
        })
    }

    pub fn is_expired(&self) -> bool {
        self.expires
            .is_some_and(|expires| expires <= unix_seconds())
    }
}

fn parse_positive_id(value: &str, label: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| format!("NXM 链接中的{label}编号无效。"))
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupMode {
    Primary,
    Forwarded,
    Standalone,
}

static PENDING_LINKS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static BRIDGE_LOCK: OnceLock<File> = OnceLock::new();
static REPAINT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

fn pending_links() -> &'static Mutex<Vec<String>> {
    PENDING_LINKS.get_or_init(|| Mutex::new(Vec::new()))
}

fn temp_bridge_dir() -> PathBuf {
    env::temp_dir().join("LMM")
}

fn bridge_info_path() -> PathBuf {
    temp_bridge_dir().join("nxm-bridge.txt")
}

fn bridge_lock_path() -> PathBuf {
    temp_bridge_dir().join("nxm-bridge.lock")
}

pub fn set_repaint_handler(handler: impl Fn() + Send + Sync + 'static) {
    let _ = REPAINT.set(Box::new(handler));
}

fn notify_repaint() {
    if let Some(handler) = REPAINT.get() {
        handler();
    }
}

/// 启动 NXM 接收桥：已有 LMM 实例时把链接转给它，否则当前进程开始接收。
pub fn initialize() -> StartupMode {
    let links: Vec<String> = env::args()
        .skip(1)
        .map(|argument| argument.trim().to_owned())
        .filter(|argument| argument.to_ascii_lowercase().starts_with("nxm://"))
        .collect();
    if !links.is_empty() && forward_to_existing(&links) {
        return StartupMode::Forwarded;
    }
    if let Some(lock) = acquire_bridge_lock() {
        let _ = BRIDGE_LOCK.set(lock);
        let _ = start_bridge_listener();
        if !links.is_empty() {
            push_pending(links);
        }
        StartupMode::Primary
    } else {
        if !links.is_empty() {
            if forward_to_existing(&links) {
                return StartupMode::Forwarded;
            }
            push_pending(links);
        }
        StartupMode::Standalone
    }
}

fn acquire_bridge_lock() -> Option<File> {
    fs::create_dir_all(temp_bridge_dir()).ok()?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(bridge_lock_path())
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(_)) => None,
    }
}

fn start_bridge_listener() -> Option<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = format!(
        "{:x}{:x}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos())
    );
    fs::write(bridge_info_path(), format!("{port}\n{token}\n")).ok()?;
    thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(stream) = incoming else {
                continue;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut reader = BufReader::new(stream);
            let mut token_line = String::new();
            if reader.read_line(&mut token_line).is_err() || token_line.trim() != token {
                continue;
            }
            let mut links = Vec::new();
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = line.trim();
                        if line.to_ascii_lowercase().starts_with("nxm://") {
                            links.push(line.to_owned());
                        }
                    }
                }
            }
            if !links.is_empty() {
                push_pending(links);
                notify_repaint();
            }
        }
    });
    Some(())
}

fn forward_to_existing(links: &[String]) -> bool {
    let Some(info) = fs::read_to_string(bridge_info_path()).ok() else {
        return false;
    };
    let mut lines = info.lines();
    let Some(Ok(port)) = lines.next().map(|line| line.trim().parse::<u16>()) else {
        return false;
    };
    let Some(token) = lines
        .next()
        .map(str::trim)
        .filter(|token| !token.is_empty())
    else {
        return false;
    };
    let Ok(address) = format!("127.0.0.1:{port}").parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(700)) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(700)));
    if writeln!(stream, "{token}").is_err() {
        return false;
    }
    for link in links {
        if writeln!(stream, "{link}").is_err() {
            return false;
        }
    }
    stream.flush().is_ok()
}

fn push_pending(links: Vec<String>) {
    let mut pending = pending_links()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    pending.extend(links);
}

pub fn take_pending_links() -> Vec<String> {
    let mut pending = pending_links()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    std::mem::take(&mut *pending)
}

pub fn has_pending_links() -> bool {
    !pending_links()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_empty()
}

#[derive(Debug, Clone, Default)]
pub struct NxmHandlerInfo {
    pub current_command: Option<String>,
    pub current_executable: Option<String>,
    pub is_lmm: bool,
    pub previous_command: Option<String>,
    pub previous_executable: Option<String>,
}

fn extract_executable(command: &str) -> Option<String> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        let path = rest[..end].trim();
        return (!path.is_empty()).then(|| path.to_owned());
    }
    command
        .split_whitespace()
        .next()
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

fn is_lmm_executable(candidate: &str, running: Option<&Path>) -> bool {
    let candidate_path = Path::new(candidate);
    if let Some(running) = running
        && paths_equal(candidate_path, running)
    {
        return true;
    }
    candidate_path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("lmm.exe"))
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

#[cfg(windows)]
mod windows_protocol {
    use std::{env, ptr::null_mut};

    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
        RegCreateKeyW, RegDeleteValueW, RegOpenKeyW, RegQueryValueExW, RegSetValueExW,
    };

    use super::{NxmHandlerInfo, extract_executable, is_lmm_executable};

    const NXM_CLASS_KEY: &str = r"Software\Classes\nxm";
    const NXM_COMMAND_KEY: &str = r"Software\Classes\nxm\shell\open\command";
    const CLASS_ROOT_COMMAND_KEY: &str = r"nxm\shell\open\command";
    const PREVIOUS_VALUE: &str = "LMMPreviousCommand";

    pub(super) fn current_handler() -> NxmHandlerInfo {
        let current = read_current_command();
        let previous = read_registry_string(HKEY_CURRENT_USER, NXM_CLASS_KEY, Some(PREVIOUS_VALUE))
            .filter(|value| !value.trim().is_empty());
        let current_executable = current.as_deref().and_then(extract_executable);
        let previous_executable = previous.as_deref().and_then(extract_executable);
        let running = env::current_exe().ok();
        let is_lmm = current_executable
            .as_deref()
            .is_some_and(|candidate| is_lmm_executable(candidate, running.as_deref()));
        NxmHandlerInfo {
            current_command: current,
            current_executable,
            is_lmm,
            previous_command: previous,
            previous_executable,
        }
    }

    pub(super) fn register_lmm_handler() -> Result<(), String> {
        let running =
            env::current_exe().map_err(|error| format!("无法定位 LMM 程序路径：{error}"))?;
        let current = read_current_command();
        let current_is_lmm = current
            .as_deref()
            .and_then(extract_executable)
            .is_some_and(|candidate| is_lmm_executable(&candidate, Some(&running)));
        if !current_is_lmm {
            match current
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(command) => write_registry_string(
                    HKEY_CURRENT_USER,
                    NXM_CLASS_KEY,
                    Some(PREVIOUS_VALUE),
                    command,
                )?,
                None => {
                    let _ = delete_registry_value(HKEY_CURRENT_USER, NXM_CLASS_KEY, PREVIOUS_VALUE);
                }
            }
        }
        // 已有其他处理程序时只改 open\command；保留原程序写入的协议类别名和
        // URL Protocol 标记，恢复命令后不会留下 LMM 的类别元数据。
        if current.is_none() {
            write_registry_string(HKEY_CURRENT_USER, NXM_CLASS_KEY, None, "URL:LMM protocol")?;
            write_registry_string(HKEY_CURRENT_USER, NXM_CLASS_KEY, Some("URL Protocol"), "")?;
        }
        let command = format!("\"{}\" \"%1\"", running.display());
        write_registry_string(HKEY_CURRENT_USER, NXM_COMMAND_KEY, None, &command)?;
        Ok(())
    }

    pub(super) fn restore_previous_handler() -> Result<(), String> {
        let previous = read_registry_string(HKEY_CURRENT_USER, NXM_CLASS_KEY, Some(PREVIOUS_VALUE))
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "没有可恢复的 nxm:// 处理程序记录。".to_owned())?;
        write_registry_string(HKEY_CURRENT_USER, NXM_COMMAND_KEY, None, &previous)?;
        let _ = delete_registry_value(HKEY_CURRENT_USER, NXM_CLASS_KEY, PREVIOUS_VALUE);
        Ok(())
    }

    fn read_current_command() -> Option<String> {
        read_registry_string(HKEY_CLASSES_ROOT, CLASS_ROOT_COMMAND_KEY, None)
            .filter(|value| !value.trim().is_empty())
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_registry_string(root: HKEY, subkey: &str, value: Option<&str>) -> Option<String> {
        let subkey = wide(subkey);
        let mut key: HKEY = null_mut();
        // SAFETY: `subkey` is NUL-terminated and `key` is writable.
        if unsafe { RegOpenKeyW(root, subkey.as_ptr(), &mut key) } != 0 {
            return None;
        }
        let value_name = value.map(wide);
        let value_ptr = value_name
            .as_ref()
            .map_or(null_mut(), |name| name.as_ptr() as *mut u16);
        let mut kind = 0u32;
        let mut size = 0u32;
        // SAFETY: the first query receives only the type and required byte count.
        let mut result = unsafe {
            RegQueryValueExW(key, value_ptr, null_mut(), &mut kind, null_mut(), &mut size)
        };
        if result != 0 || (kind != REG_SZ && kind != REG_EXPAND_SZ) || size == 0 {
            // SAFETY: `key` is an open registry key.
            unsafe { RegCloseKey(key) };
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: `buffer` has room for `size` bytes.
        result = unsafe {
            RegQueryValueExW(
                key,
                value_ptr,
                null_mut(),
                &mut kind,
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        // SAFETY: `key` is an open registry key.
        unsafe { RegCloseKey(key) };
        if result != 0 {
            return None;
        }
        let used = (size as usize / 2).min(buffer.len());
        buffer.truncate(used);
        while buffer.last() == Some(&0) {
            buffer.pop();
        }
        Some(String::from_utf16_lossy(&buffer))
    }

    fn write_registry_string(
        root: HKEY,
        subkey: &str,
        value: Option<&str>,
        data: &str,
    ) -> Result<(), String> {
        let subkey = wide(subkey);
        let mut key: HKEY = null_mut();
        // SAFETY: `subkey` is NUL-terminated and `key` is writable.
        let result = unsafe { RegCreateKeyW(root, subkey.as_ptr(), &mut key) };
        if result != 0 {
            return Err(format_registry_error(result));
        }
        let value_name = value.map(wide);
        let value_ptr = value_name
            .as_ref()
            .map_or(null_mut(), |name| name.as_ptr() as *mut u16);
        let data = wide(data);
        // SAFETY: both buffers are NUL-terminated and valid for their declared lengths.
        let result = unsafe {
            RegSetValueExW(
                key,
                value_ptr,
                0,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        // SAFETY: `key` is an open registry key.
        unsafe { RegCloseKey(key) };
        if result == 0 {
            Ok(())
        } else {
            Err(format_registry_error(result))
        }
    }

    fn delete_registry_value(root: HKEY, subkey: &str, value: &str) -> Result<(), String> {
        let subkey = wide(subkey);
        let mut key: HKEY = null_mut();
        // SAFETY: `subkey` is NUL-terminated and `key` is writable.
        let result = unsafe { RegOpenKeyW(root, subkey.as_ptr(), &mut key) };
        if result != 0 {
            return Err(format_registry_error(result));
        }
        let value = wide(value);
        // SAFETY: `value` is NUL-terminated and `key` is an open registry key.
        let result = unsafe { RegDeleteValueW(key, value.as_ptr()) };
        // SAFETY: `key` is an open registry key.
        unsafe { RegCloseKey(key) };
        if result == 0 {
            Ok(())
        } else {
            Err(format_registry_error(result))
        }
    }

    fn format_registry_error(code: u32) -> String {
        format!("无法更新 nxm:// 注册表关联（Windows 错误 {code}）。")
    }
}

#[cfg(windows)]
pub fn current_handler() -> NxmHandlerInfo {
    windows_protocol::current_handler()
}

#[cfg(windows)]
pub fn register_lmm_handler() -> Result<(), String> {
    windows_protocol::register_lmm_handler()
}

#[cfg(windows)]
pub fn restore_previous_handler() -> Result<(), String> {
    windows_protocol::restore_previous_handler()
}

#[cfg(not(windows))]
pub fn current_handler() -> NxmHandlerInfo {
    NxmHandlerInfo::default()
}

#[cfg(not(windows))]
pub fn register_lmm_handler() -> Result<(), String> {
    Err("nxm:// 一键下载目前仅支持 Windows。".to_owned())
}

#[cfg(not(windows))]
pub fn restore_previous_handler() -> Result<(), String> {
    Err("nxm:// 一键下载目前仅支持 Windows。".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nxm_links_parse_mod_file_and_signed_authorization() {
        let link = NxmLink::parse(
            "nxm://stardewvalley/mods/1915/files/160463?key=abc_DEF-123&expires=9999999999&user_id=42",
        )
        .expect("parse nxm link");
        assert_eq!(link.mod_id, 1915);
        assert_eq!(link.file_id, 160463);
        assert_eq!(link.key.as_deref(), Some("abc_DEF-123"));
        assert_eq!(link.expires, Some(9_999_999_999));
        assert!(!link.is_expired());
    }

    #[test]
    fn nxm_links_support_premium_shape_and_reject_bad_links() {
        let plain = NxmLink::parse("nxm://stardewvalley/mods/3753/files/123")
            .expect("premium-style nxm link");
        assert_eq!(plain.key, None);
        assert_eq!(plain.expires, None);

        for invalid in [
            "https://www.nexusmods.com/stardewvalley/mods/3753",
            "nxm://skyrim/mods/3753/files/123?key=abc&expires=9999999999",
            "nxm://stardewvalley/mods/3753/files/abc?key=abc&expires=9999999999",
            "nxm://stardewvalley/mods/3753/files/123?key=abc",
            "nxm://stardewvalley/mods/3753/files/123?key=abc&expires=0",
        ] {
            assert!(
                NxmLink::parse(invalid).is_err(),
                "{invalid} must be rejected"
            );
        }
    }

    #[test]
    fn expired_nxm_links_are_detected_before_download() {
        let link = NxmLink::parse("nxm://stardewvalley/mods/1/files/2?key=abc&expires=1")
            .expect("parse expired link");
        assert!(link.is_expired());
    }

    #[test]
    fn executable_paths_are_extracted_from_registry_commands() {
        assert_eq!(
            extract_executable(r#""D:\soft\GMM\gloss-mod-manager.exe" "%1""#).as_deref(),
            Some(r"D:\soft\GMM\gloss-mod-manager.exe")
        );
        assert_eq!(
            extract_executable(r"lmm.exe %1").as_deref(),
            Some("lmm.exe")
        );
        assert_eq!(extract_executable(""), None);
        assert!(is_lmm_executable(
            r"D:\old\lmm.exe",
            Some(Path::new(r"C:\new\lmm.exe"))
        ));
        assert!(!is_lmm_executable(
            r"D:\soft\GMM\gloss-mod-manager.exe",
            Some(Path::new(r"C:\new\lmm.exe"))
        ));
    }
}
