use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use crate::config;

pub const STARDEW_FOLDER: &str = "Stardew Valley";
const STEAM_APP_ID: &str = "413150";

/// 去掉用户输入两端的空白、BOM 和成对引号，得到可保存的路径文本。
pub fn clean_user_path(raw: &str) -> String {
    let mut text = raw.trim().trim_start_matches('\u{feff}').trim();
    if text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')))
    {
        text = &text[1..text.len() - 1];
    }
    text.trim().to_owned()
}

/// 通过游戏根目录中的可执行文件或内容目录判断路径是否有效。
pub fn looks_like_game_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }

    const MARKERS: [&str; 4] = [
        "Stardew Valley.exe",
        "Stardew Valley.dll",
        "StardewModdingAPI.exe",
        "StardewModdingAPI",
    ];
    if MARKERS.iter().any(|marker| path.join(marker).is_file()) {
        return true;
    }

    path.join("Stardew Valley.app")
        .join("Contents")
        .join("MacOS")
        .join("Stardew Valley")
        .is_file()
        || path
            .join("Contents")
            .join("MacOS")
            .join("Stardew Valley")
            .is_file()
}

/// SMAPI 安装状态与可读取到的版本号。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SmapiInstallation {
    pub installed: bool,
    pub smapi_version: Option<String>,
    pub game_version: Option<String>,
}

/// 检查指定游戏目录里是否安装了 SMAPI，并读取 SMAPI 与游戏版本。
///
/// 官方 SMAPI 会写入 `StardewModdingAPI.exe`、`StardewModdingAPI.dll` 和
/// `smapi-internal`。只要启动器存在，或 DLL 与内部目录同时存在，就视为已安装。
pub fn inspect_smapi(game_dir: &Path) -> SmapiInstallation {
    let game_version = detect_game_version(game_dir);
    let smapi_exe = game_dir.join("StardewModdingAPI.exe");
    let smapi_launcher = game_dir.join("StardewModdingAPI");
    let smapi_dll = game_dir.join("StardewModdingAPI.dll");
    let smapi_internal = game_dir.join("smapi-internal");

    let installed = smapi_exe.is_file()
        || smapi_launcher.is_file()
        || (smapi_dll.is_file() && smapi_internal.is_dir());
    if !installed {
        return SmapiInstallation {
            installed: false,
            smapi_version: None,
            game_version,
        };
    }

    let smapi_version = file_version(&smapi_exe)
        .or_else(|| file_version(&smapi_dll))
        .or_else(|| file_version(&smapi_launcher));
    SmapiInstallation {
        installed: true,
        smapi_version,
        game_version,
    }
}

/// 返回游戏目录中可直接启动的 SMAPI 可执行文件。
pub fn smapi_launcher_path(game_dir: &Path) -> Option<PathBuf> {
    let launcher = game_dir.join("StardewModdingAPI.exe");
    launcher.is_file().then_some(launcher)
}

/// 通过 Steam 的 `-applaunch` 参数请求启动星露谷。
///
/// Steam 尚未运行时，该命令会让 Steam 先启动，再启动指定游戏。
pub fn launch_stardew_via_steam() -> Result<String, String> {
    launch_stardew_via_steam_from(&steam_roots())
}

fn launch_stardew_via_steam_from(steam_roots: &[PathBuf]) -> Result<String, String> {
    let steam_exe = find_steam_executable(steam_roots)
        .ok_or_else(|| "未找到 Steam，请确认已安装 Steam。".to_owned())?;
    steam_launch_command(&steam_exe)
        .spawn()
        .map_err(|error| format!("无法打开 Steam：{error}"))?;
    Ok("已请求 Steam 启动星露谷；如果 Steam 尚未运行，会先打开 Steam。".to_owned())
}

fn find_steam_executable(steam_roots: &[PathBuf]) -> Option<PathBuf> {
    steam_roots
        .iter()
        .map(|root| root.join("steam.exe"))
        .find(|path| path.is_file())
}

fn steam_launch_command(steam_exe: &Path) -> Command {
    let mut command = Command::new(steam_exe);
    command.args(["-applaunch", STEAM_APP_ID]);
    command
}

/// 直接运行游戏目录中的 `StardewModdingAPI.exe`，不经过 Steam。
pub fn launch_smapi(game_dir: &Path) -> Result<String, String> {
    if !looks_like_game_dir(game_dir) {
        return Err("未找到有效的星露谷游戏目录，请先在“设置”页配置游戏路径。".to_owned());
    }
    let launcher = smapi_launcher_path(game_dir)
        .ok_or_else(|| "未找到 StardewModdingAPI.exe，请先在“设置”页安装 SMAPI。".to_owned())?;
    Command::new(&launcher)
        .current_dir(game_dir)
        .spawn()
        .map_err(|error| format!("无法启动 StardewModdingAPI.exe：{error}"))?;
    Ok("已启动 StardewModdingAPI.exe。".to_owned())
}

fn detect_game_version(game_dir: &Path) -> Option<String> {
    file_version(&game_dir.join("Stardew Valley.dll"))
        .or_else(|| file_version(&game_dir.join("Stardew Valley.exe")))
        .or_else(|| {
            fs::read_to_string(game_dir.join("Stardew Valley.deps.json"))
                .ok()
                .and_then(|contents| parse_deps_game_version(&contents))
        })
}

fn parse_deps_game_version(contents: &str) -> Option<String> {
    let marker = "\"Stardew Valley/";
    let start = contents.find(marker)? + marker.len();
    let rest = &contents[start..];
    let end = rest.find('"')?;
    normalize_version(rest[..end].trim())
}

/// 统一成点分版本号，并去掉末尾多余的 `.0`（如 4.5.2.0 → 4.5.2）。
fn normalize_version(raw: &str) -> Option<String> {
    let mut parts = raw
        .split('.')
        .map(|part| part.trim().parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        return None;
    }
    while parts.len() > 2 && parts.last() == Some(&0) {
        parts.pop();
    }
    Some(
        parts
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join("."),
    )
}

#[cfg(target_os = "windows")]
fn file_version(path: &Path) -> Option<String> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    #[repr(C)]
    struct VsFixedFileInfo {
        signature: u32,
        struct_version: u32,
        file_version_ms: u32,
        file_version_ls: u32,
        product_version_ms: u32,
        product_version_ls: u32,
        file_flags_mask: u32,
        file_flags: u32,
        file_os: u32,
        file_type: u32,
        file_subtype: u32,
        file_date_ms: u32,
        file_date_ls: u32,
    }

    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut handle = 0u32;

    // SAFETY: `wide_path` is a NUL-terminated UTF-16 path and `handle` is writable.
    let size = unsafe { GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }

    let mut block = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `block` has at least `size` bytes and is correctly aligned for the API output.
    let loaded =
        unsafe { GetFileVersionInfoW(wide_path.as_ptr(), 0, size, block.as_mut_ptr().cast()) };
    if loaded == 0 {
        return None;
    }

    let root = [u16::from(b'\\'), 0];
    let mut info = std::ptr::null_mut::<c_void>();
    let mut info_len = 0u32;
    // SAFETY: `block` contains the version resource loaded above; `root` is NUL-terminated.
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            root.as_ptr(),
            &mut info,
            &mut info_len,
        )
    };
    if found == 0 || info.is_null() || (info_len as usize) < std::mem::size_of::<VsFixedFileInfo>()
    {
        return None;
    }

    // SAFETY: the API confirmed `info` points to a full VS_FIXEDFILEINFO structure.
    let fixed = unsafe { &*info.cast::<VsFixedFileInfo>() };
    if fixed.signature != 0xFEEF_04BD {
        return None;
    }

    normalize_version(&format!(
        "{}.{}.{}.{}",
        fixed.file_version_ms >> 16,
        fixed.file_version_ms & 0xFFFF,
        fixed.file_version_ls >> 16,
        fixed.file_version_ls & 0xFFFF
    ))
}

#[cfg(not(target_os = "windows"))]
fn file_version(_path: &Path) -> Option<String> {
    None
}

/// 自动查找星露谷：先检查 Steam（含多库目录），再检查常见的 GOG / Xbox 位置。
pub fn detect_stardew_path() -> Option<PathBuf> {
    for steam_root in steam_roots() {
        if let Some(game_dir) = find_in_steam_root(&steam_root) {
            return Some(game_dir);
        }
    }
    other_game_candidates()
        .into_iter()
        .find(|candidate| looks_like_game_dir(candidate))
}

/// 从单个 Steam 根目录及其 libraryfolders.vdf 列出的库中寻找游戏。
pub fn find_in_steam_root(steam_root: &Path) -> Option<PathBuf> {
    steam_library_paths(steam_root)
        .into_iter()
        .find_map(|library| steam_library_game_path(&library))
}

fn steam_library_paths(steam_root: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![steam_root.to_path_buf()];
    let library_folders = steam_root.join("steamapps").join("libraryfolders.vdf");
    if let Ok(contents) = fs::read_to_string(library_folders) {
        for library in parse_library_paths(&contents) {
            if !libraries.contains(&library) {
                libraries.push(library);
            }
        }
    }
    libraries
}

fn steam_library_game_path(library: &Path) -> Option<PathBuf> {
    let steamapps = library.join("steamapps");
    let manifest = steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf"));
    let install_dir = fs::read_to_string(manifest)
        .ok()
        .and_then(|contents| find_install_dir(&contents))
        .unwrap_or_else(|| STARDEW_FOLDER.to_owned());
    let game_dir = steamapps.join("common").join(install_dir);
    looks_like_game_dir(&game_dir).then_some(game_dir)
}

fn find_install_dir(manifest: &str) -> Option<String> {
    let tokens = quoted_tokens(manifest);
    tokens
        .windows(2)
        .find(|pair| pair[0].eq_ignore_ascii_case("installdir"))
        .map(|pair| pair[1].clone())
        .filter(|name| is_plain_folder_name(name))
}

fn is_plain_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':'])
}

fn parse_library_paths(contents: &str) -> Vec<PathBuf> {
    let tokens = quoted_tokens(contents);
    let mut libraries = Vec::new();
    let mut index = 0;

    while index + 1 < tokens.len() {
        let key = tokens[index].trim();
        let value = tokens[index + 1].trim();
        if key.eq_ignore_ascii_case("path") {
            if !value.is_empty() {
                libraries.push(PathBuf::from(value));
            }
            index += 2;
        } else if key.parse::<u32>().is_ok() && (value.contains('\\') || value.contains('/')) {
            // 旧版 libraryfolders.vdf 直接使用 "1" "D:\\SteamLibrary"。
            libraries.push(PathBuf::from(value));
            index += 2;
        } else {
            index += 1;
        }
    }
    libraries
}

/// 提取 VDF 中的带引号字符串，并处理 \\ 与 \" 转义。
fn quoted_tokens(contents: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = contents.chars();
    while let Some(character) = chars.next() {
        if character != '"' {
            continue;
        }

        let mut token = String::new();
        let mut escaped = false;
        for inner in chars.by_ref() {
            if escaped {
                match inner {
                    'n' => token.push('\n'),
                    't' => token.push('\t'),
                    '"' => token.push('"'),
                    '\\' => token.push('\\'),
                    other => token.push(other),
                }
                escaped = false;
            } else if inner == '\\' {
                escaped = true;
            } else if inner == '"' {
                break;
            } else {
                token.push(inner);
            }
        }
        tokens.push(token);
    }
    tokens
}

fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    #[cfg(target_os = "windows")]
    {
        for (key, value) in [
            ("HKCU\\Software\\Valve\\Steam", "SteamPath"),
            ("HKLM\\SOFTWARE\\WOW6432Node\\Valve\\Steam", "InstallPath"),
            ("HKLM\\SOFTWARE\\Valve\\Steam", "InstallPath"),
        ] {
            if let Some(path) = query_registry_string(key, value) {
                push_unique(&mut roots, PathBuf::from(path));
            }
        }
        for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(base) = env::var_os(variable) {
                push_unique(&mut roots, PathBuf::from(base).join("Steam"));
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
            push_unique(&mut roots, PathBuf::from(data_home).join("Steam"));
        }
        if let Some(home) = env::var_os("HOME") {
            let home = PathBuf::from(home);
            for relative in [
                ".steam/steam",
                ".local/share/Steam",
                ".var/app/com.valvesoftware.Steam/.local/share/Steam",
            ] {
                push_unique(&mut roots, home.join(relative));
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME") {
            push_unique(
                &mut roots,
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Steam"),
            );
        }
    }

    roots
}

fn other_game_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    #[cfg(target_os = "windows")]
    {
        for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(base) = env::var_os(variable) {
                push_unique(
                    &mut candidates,
                    PathBuf::from(base)
                        .join("GOG Galaxy")
                        .join("Games")
                        .join(STARDEW_FOLDER),
                );
            }
        }
        push_unique(
            &mut candidates,
            PathBuf::from(r"C:\GOG Games").join(STARDEW_FOLDER),
        );
        push_unique(
            &mut candidates,
            PathBuf::from(r"C:\XboxGames")
                .join(STARDEW_FOLDER)
                .join("Content"),
        );
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(home) = env::var_os("HOME") {
            push_unique(
                &mut candidates,
                PathBuf::from(home).join("GOG Games").join(STARDEW_FOLDER),
            );
        }
    }

    #[cfg(target_os = "macos")]
    {
        push_unique(
            &mut candidates,
            PathBuf::from("/Applications").join("Stardew Valley.app"),
        );
    }

    candidates
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !path.as_os_str().is_empty() && !paths.contains(&path) {
        paths.push(path);
    }
}

#[cfg(target_os = "windows")]
fn query_registry_string(key: &str, value: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("reg")
        .args(["query", key, "/v", value])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_reg_query_output(&String::from_utf8_lossy(&output.stdout), value)
}

#[cfg(any(target_os = "windows", test))]
fn parse_reg_query_output(output: &str, value_name: &str) -> Option<String> {
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(value_name) else {
            continue;
        };
        if !rest.chars().next().is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix("REG_SZ")
            .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))?
            .trim();
        if !rest.is_empty() {
            return Some(rest.to_owned());
        }
    }
    None
}

/// 手动设置保存在当前用户的应用配置目录，不影响游戏安装目录。
pub fn config_file_path() -> Option<PathBuf> {
    config::manager_file("game_path.txt")
}

pub fn read_manual_path_from(file: &Path) -> Option<String> {
    let contents = fs::read_to_string(file).ok()?;
    let cleaned = clean_user_path(&contents);
    (!cleaned.is_empty()).then_some(cleaned)
}

/// 传入 None 或空路径时删除手动设置，恢复使用自动检测结果。
pub fn write_manual_path_to(file: &Path, raw_path: Option<&str>) -> io::Result<()> {
    let cleaned = raw_path.map(clean_user_path).unwrap_or_default();
    if cleaned.is_empty() {
        return match fs::remove_file(file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, format!("{cleaned}\n"))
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
                "lmm-test-{}-{label}-{nonce}-{}",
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

    fn write_file(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(path, b"").expect("write temp file");
    }

    fn make_game_dir(root: &Path) -> PathBuf {
        let game = root.join("common").join(STARDEW_FOLDER);
        write_file(&game.join("Stardew Valley.exe"));
        game
    }

    #[test]
    fn user_path_is_trimmed_and_unquoted() {
        assert_eq!(
            clean_user_path("  \u{feff}\"E:\\SteamLibrary\\Stardew Valley\"  \r\n"),
            "E:\\SteamLibrary\\Stardew Valley"
        );
        assert_eq!(
            clean_user_path("  'D:\\Games\\Stardew Valley' "),
            "D:\\Games\\Stardew Valley"
        );
        assert_eq!(clean_user_path("   "), "");
    }

    #[test]
    fn game_directory_needs_a_known_game_marker() {
        let temp = TempDir::new("markers");
        assert!(!looks_like_game_dir(&temp.0));

        let game = temp.0.join("Stardew Valley");
        fs::create_dir_all(&game).expect("create game dir");
        assert!(!looks_like_game_dir(&game));

        write_file(&game.join("Stardew Valley.exe"));
        assert!(looks_like_game_dir(&game));
    }

    #[test]
    fn library_parser_supports_modern_and_legacy_vdf() {
        let modern = r#"
            "libraryfolders"
            {
                "0"
                {
                    "path" "D:\\SteamLibrary"
                    "apps" { "413150" "691846347" }
                }
                "1"
                {
                    "path" "E:\\Games\\Steam"
                }
            }
        "#;
        assert_eq!(
            parse_library_paths(modern),
            vec![
                PathBuf::from(r"D:\SteamLibrary"),
                PathBuf::from(r"E:\Games\Steam")
            ]
        );

        let legacy = r#"
            "libraryfolders"
            {
                "1" "F:\\SteamLibrary"
                "2" "G:\\SteamLibrary"
            }
        "#;
        assert_eq!(
            parse_library_paths(legacy),
            vec![
                PathBuf::from(r"F:\SteamLibrary"),
                PathBuf::from(r"G:\SteamLibrary")
            ]
        );
    }

    #[test]
    fn steam_root_finds_game_in_a_secondary_library() {
        let temp = TempDir::new("steam");
        let steam_root = temp.0.join("steam");
        let library = temp.0.join("second-library");
        let game = make_game_dir(&library.join("steamapps"));

        let escaped_library = library.to_string_lossy().replace('\\', "\\\\");
        let vdf = format!(
            "\"libraryfolders\"\n{{\n    \"0\"\n    {{\n        \"path\" \"{escaped_library}\"\n    }}\n}}\n"
        );
        write_file(&steam_root.join("steamapps").join("libraryfolders.vdf"));
        fs::write(steam_root.join("steamapps").join("libraryfolders.vdf"), vdf).expect("write vdf");

        assert_eq!(find_in_steam_root(&steam_root), Some(game));
    }

    #[test]
    fn steam_launch_uses_the_installed_client_and_app_id() {
        let temp = TempDir::new("steam-launch");
        let first_root = temp.0.join("empty-steam");
        let second_root = temp.0.join("steam");
        fs::create_dir_all(&first_root).expect("create first root");
        write_file(&second_root.join("steam.exe"));

        let steam_exe = second_root.join("steam.exe");
        assert_eq!(
            find_steam_executable(&[first_root.clone(), second_root]),
            Some(steam_exe.clone())
        );
        assert_eq!(
            find_steam_executable(std::slice::from_ref(&first_root)),
            None
        );

        let command = steam_launch_command(&steam_exe);
        assert_eq!(command.get_program(), steam_exe.as_os_str());
        assert_eq!(
            command
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["-applaunch", "413150"]
        );

        let error = launch_stardew_via_steam_from(&[first_root])
            .expect_err("missing Steam executable should be reported");
        assert!(error.contains("未找到 Steam"));
    }

    #[test]
    fn smapi_launch_requires_a_valid_game_and_launcher() {
        let temp = TempDir::new("smapi-launch");
        let game = make_game_dir(&temp.0.join("steamapps"));

        assert_eq!(smapi_launcher_path(&game), None);
        let error = launch_smapi(&game).expect_err("missing SMAPI launcher should be reported");
        assert!(error.contains("StardewModdingAPI.exe"));

        let error = launch_smapi(&temp.0.join("missing"))
            .expect_err("invalid game directory should be reported");
        assert!(error.contains("游戏目录"));

        write_file(&game.join("StardewModdingAPI.exe"));
        assert_eq!(
            smapi_launcher_path(&game),
            Some(game.join("StardewModdingAPI.exe"))
        );
    }

    #[test]
    fn manifest_install_dir_uses_a_safe_plain_folder_name() {
        let manifest =
            "\"AppState\"\n{\n    \"appid\" \"413150\"\n    \"installdir\" \"Stardew Valley\"\n}\n";
        assert_eq!(find_install_dir(manifest).as_deref(), Some(STARDEW_FOLDER));

        let unsafe_manifest = "\"AppState\" { \"installdir\" \"..\\\\Other\" }";
        assert_eq!(find_install_dir(unsafe_manifest), None);
    }

    #[cfg(any(target_os = "windows", test))]
    #[test]
    fn registry_query_output_extracts_steam_path() {
        let output = "HKEY_CURRENT_USER\\Software\\Valve\\Steam\r\n    SteamPath    REG_SZ    d:/soft/steam\r\n\r\nEnd of search: 1 match(s) found.\r\n";
        assert_eq!(
            parse_reg_query_output(output, "SteamPath").as_deref(),
            Some("d:/soft/steam")
        );
        assert_eq!(parse_reg_query_output(output, "InstallPath"), None);
    }

    #[test]
    fn manual_path_round_trips_and_can_be_removed() {
        let temp = TempDir::new("config");
        let config = temp.0.join("LMM").join("game_path.txt");
        assert_eq!(read_manual_path_from(&config), None);

        write_manual_path_to(&config, Some("  \"E:\\SteamLibrary\\Stardew Valley\"  "))
            .expect("save manual path");
        assert_eq!(
            read_manual_path_from(&config).as_deref(),
            Some(r"E:\SteamLibrary\Stardew Valley")
        );

        write_manual_path_to(&config, None).expect("remove manual path");
        assert!(!config.exists());
        assert_eq!(read_manual_path_from(&config), None);
        write_manual_path_to(&config, None).expect("removing a missing file is fine");
    }

    #[test]
    fn versions_are_normalized_and_deps_fallback_works() {
        assert_eq!(normalize_version("4.5.2.0").as_deref(), Some("4.5.2"));
        assert_eq!(
            normalize_version("1.6.15.24356").as_deref(),
            Some("1.6.15.24356")
        );
        assert_eq!(normalize_version("1.6.0.0").as_deref(), Some("1.6"));
        assert_eq!(normalize_version("not-a-version"), None);

        let deps = r#"{ "targets": { ".NETCoreApp,Version=v6.0": { "Stardew Valley/1.6.15.24356": {} } } }"#;
        assert_eq!(
            parse_deps_game_version(deps).as_deref(),
            Some("1.6.15.24356")
        );
    }

    #[test]
    fn smapi_installation_is_detected_and_reports_game_version() {
        let temp = TempDir::new("smapi");
        let game = make_game_dir(&temp.0.join("steamapps"));
        fs::write(
            game.join("Stardew Valley.deps.json"),
            r#"{ "targets": { "Stardew Valley/1.6.15.24356": {} } }"#,
        )
        .expect("write deps json");

        let status = inspect_smapi(&game);
        assert!(!status.installed);
        assert_eq!(status.smapi_version, None);
        assert_eq!(status.game_version.as_deref(), Some("1.6.15.24356"));

        write_file(&game.join("smapi-internal").join("config.json"));
        write_file(&game.join("StardewModdingAPI.dll"));
        assert!(inspect_smapi(&game).installed);

        write_file(&game.join("StardewModdingAPI.exe"));
        let status = inspect_smapi(&game);
        assert!(status.installed);
        assert_eq!(status.game_version.as_deref(), Some("1.6.15.24356"));
    }

    #[test]
    fn smapi_requires_its_own_markers() {
        let temp = TempDir::new("smapi-missing");
        let game = make_game_dir(&temp.0.join("steamapps"));
        assert!(!inspect_smapi(&game).installed);

        fs::create_dir_all(game.join("smapi-internal")).expect("create smapi-internal");
        assert!(!inspect_smapi(&game).installed);
    }
}
