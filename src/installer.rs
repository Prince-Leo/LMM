use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// SMAPI 官方下载页面；压缩包链接从该页面动态解析，避免写死版本号。
pub const OFFICIAL_DOWNLOAD_PAGE: &str = "https://smapi.io/";
const RELEASE_PREFIX: &str = "https://github.com/Pathoschild/SMAPI/releases/download/";
const INSTALLER_FILE_PREFIX: &str = "SMAPI-";
const INSTALLER_FILE_SUFFIX: &str = "-installer.zip";
const STALE_INSTALLER_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const MANAGER_DIR_NAME: &str = "LMManager";
const WORK_DIR_NAME: &str = ".work";
const GUIDE_FILE_NAME: &str = "使用说明.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerDownload {
    pub version: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallerProgress {
    Resolving,
    Downloading {
        version: String,
        received: u64,
        total: Option<u64>,
    },
    Extracting {
        version: String,
    },
    Launching {
        version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerOutcome {
    pub version: String,
    pub script: String,
}

#[derive(Debug)]
pub enum InstallerEvent {
    Progress(InstallerProgress),
    Finished(Result<InstallerOutcome, String>),
}

/// 在后台线程中准备安装包（优先复用本地缓存，没有时才从官网下载）并启动当前平台的交互式安装脚本。
pub fn spawn_smapi_installer() -> Receiver<InstallerEvent> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = run_installer(&sender);
        let _ = sender.send(InstallerEvent::Finished(result));
    });
    receiver
}

/// 在用户文档文件夹创建 `LMManager`，写入使用说明，并清理上次异常退出遗留的工作目录。
pub fn initialize_manager_directory() {
    if let Ok(base) = ensure_manager_dir() {
        cleanup_older_than(&base.join(WORK_DIR_NAME), STALE_INSTALLER_AGE);
        #[cfg(target_os = "windows")]
        {
            // 清理旧版本遗留在缓存目录或 TEMP 下的安装工作目录。
            if let Some(local) = env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
                cleanup_older_than(
                    &PathBuf::from(local).join("LMM").join("smapi-installer"),
                    STALE_INSTALLER_AGE,
                );
            }
            cleanup_older_than(
                &env::temp_dir().join("LMM").join("smapi-installer"),
                STALE_INSTALLER_AGE,
            );
        }
    }
}

fn cleanup_older_than(root: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let is_stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age > max_age);
        if is_stale {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn run_installer(sender: &Sender<InstallerEvent>) -> Result<InstallerOutcome, String> {
    let base = ensure_manager_dir()?;
    let prepared = prepare_installer(sender, &base)?;
    if !send_progress(
        sender,
        InstallerProgress::Launching {
            version: prepared.version.clone(),
        },
    ) {
        return Err("安装任务已取消。".to_owned());
    }
    let child = launch_installer(&prepared.script)
        .map_err(|error| format!("无法启动 SMAPI 安装程序：{error}"))?;
    drop(child);
    Ok(InstallerOutcome {
        version: prepared.version,
        script: installer_script_name().to_owned(),
    })
}

fn send_progress(sender: &Sender<InstallerEvent>, progress: InstallerProgress) -> bool {
    sender.send(InstallerEvent::Progress(progress)).is_ok()
}

fn resolve_latest_download() -> Result<InstallerDownload, String> {
    let agent = http_agent(Duration::from_secs(30));
    let mut response = agent
        .get(OFFICIAL_DOWNLOAD_PAGE)
        .call()
        .map_err(|error| format!("无法访问 SMAPI 官网：{error}"))?;
    let html = response
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("读取 SMAPI 官网页面失败：{error}"))?;
    parse_installer_download(&html)
        .ok_or_else(|| "未能在 SMAPI 官网页面上找到安装包下载链接。".to_owned())
}

/// 从官网页面的 HTML 中找出当前版本的 `SMAPI-x.y.z-installer.zip` 链接。
fn parse_installer_download(html: &str) -> Option<InstallerDownload> {
    for segment in html.split(RELEASE_PREFIX).skip(1) {
        let Some(end) = segment.find(['"', '\'', '<', ' ', '\r', '\n']) else {
            continue;
        };
        let path = &segment[..end];
        let Some((version, file_name)) = path.split_once('/') else {
            continue;
        };
        if version.is_empty()
            || !version.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-')
            })
        {
            continue;
        }
        if file_name != format!("{INSTALLER_FILE_PREFIX}{version}{INSTALLER_FILE_SUFFIX}") {
            continue;
        }
        return Some(InstallerDownload {
            version: version.to_owned(),
            url: format!("{RELEASE_PREFIX}{path}"),
        });
    }
    None
}

fn http_agent(global_timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(global_timeout))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent("LMM/0.1.0 (Stardew Valley mod manager)")
        .build()
        .into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreparedInstaller {
    version: String,
    script: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedInstaller {
    version: String,
    script: PathBuf,
}

/// 优先复用 `LMManager` 中已解压的安装器或已下载的 zip；两者都没有时才访问官网。
fn prepare_installer(
    sender: &Sender<InstallerEvent>,
    base: &Path,
) -> Result<PreparedInstaller, String> {
    if let Some(cached) = find_extracted_cache(base) {
        if let Some(installer_dir) = cached.script.parent() {
            localize_installer_scripts(installer_dir)?;
        }
        return Ok(PreparedInstaller {
            version: cached.version,
            script: cached.script,
        });
    }

    if let Some((version, archive_path)) = find_archive_cache(base) {
        if !send_progress(
            sender,
            InstallerProgress::Extracting {
                version: version.clone(),
            },
        ) {
            return Err("安装任务已取消。".to_owned());
        }
        return install_archive_into_cache(&archive_path, base, &version);
    }

    if !send_progress(sender, InstallerProgress::Resolving) {
        return Err("安装任务已取消。".to_owned());
    }
    let download = resolve_latest_download()?;
    if !send_progress(sender, InstallerProgress::Resolving) {
        return Err("安装任务已取消。".to_owned());
    }
    let archive_path = base.join(format!(
        "{INSTALLER_FILE_PREFIX}{}{INSTALLER_FILE_SUFFIX}",
        download.version
    ));
    let result = (|| {
        download_archive(sender, &download, &archive_path)?;
        if !send_progress(
            sender,
            InstallerProgress::Extracting {
                version: download.version.clone(),
            },
        ) {
            return Err("安装任务已取消。".to_owned());
        }
        install_archive_into_cache(&archive_path, base, &download.version)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&archive_path);
    }
    result
}

fn install_archive_into_cache(
    archive_path: &Path,
    base: &Path,
    version: &str,
) -> Result<PreparedInstaller, String> {
    let work_dir = create_work_dir(base)?;
    let result = (|| {
        let extract_dir = work_dir.join("extracted");
        extract_archive(archive_path, &extract_dir)?;
        let staged_script = find_installer_script(&extract_dir)
            .ok_or_else(|| "SMAPI 压缩包中未找到当前平台的安装脚本。".to_owned())?;
        let staged_root = staged_script
            .parent()
            .ok_or_else(|| "SMAPI 安装脚本缺少所在目录。".to_owned())?
            .to_path_buf();
        localize_installer_scripts(&staged_root)?;

        let final_dir = base.join(format!("{INSTALLER_FILE_PREFIX}{version}"));
        if final_dir.exists() {
            fs::remove_dir_all(&final_dir)
                .map_err(|error| format!("无法更新已缓存的 SMAPI 安装器：{error}"))?;
        }
        fs::rename(&staged_root, &final_dir)
            .map_err(|error| format!("无法保存解压后的 SMAPI 安装器：{error}"))?;

        let script = final_dir.join(installer_script_name());
        if !script.is_file() {
            return Err("保存后的 SMAPI 安装器中缺少安装脚本。".to_owned());
        }
        Ok(PreparedInstaller {
            version: version.to_owned(),
            script,
        })
    })();
    let _ = fs::remove_dir_all(work_dir);
    result
}

fn version_is_valid(version: &str) -> bool {
    !version.is_empty()
        && version
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '-'))
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect()
}

fn version_from_extracted_dir_name(name: &str) -> Option<String> {
    let version = name.strip_prefix(INSTALLER_FILE_PREFIX)?;
    let version = version.strip_suffix("-installer").unwrap_or(version);
    version_is_valid(version).then(|| version.to_owned())
}

fn version_from_archive_name(name: &str) -> Option<String> {
    let version = name
        .strip_prefix(INSTALLER_FILE_PREFIX)?
        .strip_suffix(INSTALLER_FILE_SUFFIX)?;
    version_is_valid(version).then(|| version.to_owned())
}

fn find_extracted_cache(base: &Path) -> Option<CachedInstaller> {
    let script_name = installer_script_name();
    if script_name.is_empty() {
        return None;
    }
    let mut best: Option<(Vec<u64>, CachedInstaller)> = None;
    for entry in fs::read_dir(base).ok()?.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(version) = version_from_extracted_dir_name(name) else {
            continue;
        };
        let script = path.join(script_name);
        if !script.is_file() {
            continue;
        }
        let key = version_key(&version);
        if best.as_ref().is_none_or(|(best_key, _)| key > *best_key) {
            best = Some((key, CachedInstaller { version, script }));
        }
    }
    best.map(|(_, cached)| cached)
}

fn find_archive_cache(base: &Path) -> Option<(String, PathBuf)> {
    let mut best: Option<(Vec<u64>, String, PathBuf)> = None;
    for entry in fs::read_dir(base).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(version) = version_from_archive_name(name) else {
            continue;
        };
        let key = version_key(&version);
        if best.as_ref().is_none_or(|(best_key, _, _)| key > *best_key) {
            best = Some((key, version, path));
        }
    }
    best.map(|(_, version, path)| (version, path))
}

fn download_archive(
    sender: &Sender<InstallerEvent>,
    download: &InstallerDownload,
    destination: &Path,
) -> Result<(), String> {
    let agent = http_agent(Duration::from_secs(300));
    let mut response = agent
        .get(&download.url)
        .call()
        .map_err(|error| format!("下载 SMAPI 安装包失败：{error}"))?;
    let total = response.body().content_length();
    let mut reader = response.body_mut().as_reader();
    let mut file = fs::File::create(destination)
        .map_err(|error| format!("无法创建安装包临时文件：{error}"))?;

    let mut buffer = [0u8; 64 * 1024];
    let mut received = 0u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    if !report_download(sender, download, received, total) {
        return Err("安装任务已取消。".to_owned());
    }

    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("下载 SMAPI 安装包失败：{error}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| format!("写入 SMAPI 安装包失败：{error}"))?;
        received += read as u64;
        if last_report.elapsed() >= Duration::from_millis(100) {
            if !report_download(sender, download, received, total) {
                return Err("安装任务已取消。".to_owned());
            }
            last_report = Instant::now();
        }
    }
    file.flush()
        .map_err(|error| format!("写入 SMAPI 安装包失败：{error}"))?;
    if !report_download(sender, download, received, total) {
        return Err("安装任务已取消。".to_owned());
    }

    if let Some(total) = total
        && received != total
    {
        return Err(format!(
            "SMAPI 安装包下载不完整：应为 {total} 字节，实际收到 {received} 字节。"
        ));
    }
    if received == 0 {
        return Err("下载到的 SMAPI 安装包为空。".to_owned());
    }
    Ok(())
}

fn report_download(
    sender: &Sender<InstallerEvent>,
    download: &InstallerDownload,
    received: u64,
    total: Option<u64>,
) -> bool {
    send_progress(
        sender,
        InstallerProgress::Downloading {
            version: download.version.clone(),
            received,
            total,
        },
    )
}

fn extract_archive(archive_path: &Path, destination: &Path) -> Result<(), String> {
    let file =
        fs::File::open(archive_path).map_err(|error| format!("无法读取 SMAPI 安装包：{error}"))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| format!("SMAPI 安装包不是有效的 zip 文件：{error}"))?;
    fs::create_dir_all(destination).map_err(|error| format!("无法创建解压目录：{error}"))?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("读取 SMAPI 安装包内容失败：{error}"))?;
        let Some(relative_path) = entry.enclosed_name() else {
            return Err("SMAPI 安装包中包含不安全的路径。".to_owned());
        };
        let output_path = destination.join(relative_path);

        if entry.is_dir() {
            fs::create_dir_all(&output_path)
                .map_err(|error| format!("无法创建解压子目录：{error}"))?;
            continue;
        }
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("无法创建解压子目录：{error}"))?;
        }

        let mut output =
            fs::File::create(&output_path).map_err(|error| format!("无法写入解压文件：{error}"))?;
        io::copy(&mut entry, &mut output)
            .map_err(|error| format!("解压 SMAPI 安装包失败：{error}"))?;

        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode()
            && mode != 0
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&output_path, fs::Permissions::from_mode(mode))
                .map_err(|error| format!("设置安装脚本权限失败：{error}"))?;
        }
    }
    Ok(())
}

/// 用户文档文件夹中的 LMManager 目录。Windows 下通过系统 Known Folder API 获取，
/// 因此 OneDrive 等重定向的“文档”文件夹也会被正确识别。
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

fn ensure_manager_dir() -> Result<PathBuf, String> {
    let documents = documents_directory().ok_or_else(|| "无法定位用户文档文件夹。".to_owned())?;
    let base = documents.join(MANAGER_DIR_NAME);
    fs::create_dir_all(&base).map_err(|error| format!("无法创建 LMManager 文件夹：{error}"))?;
    ensure_guide(&base)?;
    Ok(base)
}

fn ensure_guide(base: &Path) -> Result<(), String> {
    let guide_path = base.join(GUIDE_FILE_NAME);
    if guide_path.exists() {
        return Ok(());
    }
    fs::write(&guide_path, GUIDE_TEXT)
        .map_err(|error| format!("无法写入 LMManager 使用说明：{error}"))
}

fn create_work_dir(base: &Path) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let work_dir = base
        .join(WORK_DIR_NAME)
        .join(format!("run-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&work_dir).map_err(|error| format!("无法创建安装工作目录：{error}"))?;
    Ok(work_dir)
}

/// 保留官方三个启动脚本的安装器逻辑，仅将提示信息和注释汉化。
fn localize_installer_scripts(installer_dir: &Path) -> Result<(), String> {
    let scripts = [
        (
            "install on Windows.bat",
            WINDOWS_INSTALL_SCRIPT.replace('\n', "\r\n"),
        ),
        (
            "install on Windows.ps1",
            format!("\u{feff}{}", WINDOWS_INSTALL_PS1.replace('\n', "\r\n")),
        ),
        ("install on Linux.sh", LINUX_INSTALL_SCRIPT.to_owned()),
        ("install on macOS.command", MACOS_INSTALL_SCRIPT.to_owned()),
    ];
    for (file_name, contents) in scripts {
        let path = installer_dir.join(file_name);
        fs::write(&path, contents)
            .map_err(|error| format!("无法写入汉化后的 {file_name}：{error}"))?;
    }
    Ok(())
}

const GUIDE_TEXT: &str = r#"LMManager 使用说明

这个文件夹由 LMM 自动创建，用来保存 SMAPI 官方安装器。安装包只需下载一次，
以后点击“安装 SMAPI”或“卸载 SMAPI”都会直接复用这里的本地文件，不再重复访问官网。

文件夹里会包含：
- SMAPI-x.y.z-installer.zip：从 SMAPI 官网下载的原始安装包。
- SMAPI-x.y.z：已经解压的安装器，三个启动脚本的提示已汉化为中文。
- 使用说明.txt：本说明。
- .work：下载或解压时临时使用的工作目录，完成后会自动清理。

安装或卸载 SMAPI：
1. 在 LMM 的设置页点击“安装 SMAPI”或“卸载 SMAPI”。
2. 程序会打开一个单独的安装窗口，请按窗口里的提示操作。
3. 如果询问要把 SMAPI 安装到哪里，请选择星露谷所在的游戏文件夹。
4. 当窗口询问 “What do you want to do?” 时：
   - 输入 1 并按回车：安装 SMAPI。
   - 输入 2 并按回车：卸载 SMAPI。
5. 完成后关闭安装窗口，回到 LMM 设置页，状态和版本会自动更新。

提示：
- 安装或卸载由 SMAPI 官方安装器完成，LMM 不会替你选择选项，也不会静默安装。
- 三个启动脚本里的启动提示已经汉化；SMAPI 安装器自身的交互菜单仍是官方英文界面。
- 安装窗口运行期间，请不要删除或移动这个文件夹里的 SMAPI 文件。
"#;

const WINDOWS_INSTALL_SCRIPT: &str = r##"@echo off
setlocal
REM LMM: launch the localized PowerShell helper in this console window.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install on Windows.ps1"
exit /b %ERRORLEVEL%
"##;

const WINDOWS_INSTALL_PS1: &str = r#"$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = [Console]::OutputEncoding
$installerDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$tempDir = [System.IO.Path]::GetTempPath().TrimEnd('\')
if ($installerDir.IndexOf($tempDir, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
    Write-Host '提示：安装程序不能直接从压缩包内运行，请先完整解压。'
    Write-Host ''
    Read-Host '按回车键关闭窗口'
    exit 1
}

$dll = Join-Path $installerDir 'internal\windows\SMAPI.Installer.dll'
$exe = Join-Path $installerDir 'internal\windows\SMAPI.Installer.exe'
if (-not (Test-Path -LiteralPath $dll)) {
    Write-Host '安装文件不完整，可能被杀毒软件隔离了。'
    Write-Host "缺少文件：$dll"
    Write-Host ''
    Read-Host '按回车键关闭窗口'
    exit 1
}
if (-not (Test-Path -LiteralPath $exe)) {
    Write-Host '安装文件不完整，可能被杀毒软件隔离了。'
    Write-Host "缺少文件：$exe"
    Write-Host ''
    Read-Host '按回车键关闭窗口'
    exit 1
}

& $exe
if ($LASTEXITCODE -ne 0) {
    Write-Host ''
    Write-Host 'SMAPI 安装程序运行失败，请查看上方错误信息。'
    Write-Host ''
    Read-Host '按回车键关闭窗口'
    exit 1
}
exit 0
"#;

const LINUX_INSTALL_SCRIPT: &str = r##"#!/usr/bin/env bash

# LMM：保留官方 SMAPI 安装器启动逻辑，并将提示信息汉化。
# 如果当前没有可用终端，尝试自动打开一个终端窗口。
function open_in_terminal {
    if which konsole 2>&1 >/dev/null; then
        konsole -e $1
    elif which alacritty 2>&1 >/dev/null; then
        alacritty -e $1
    elif which gnome-terminal 2>&1 >/dev/null; then
        gnome-terminal -- $1
    elif which xterm 2>&1 >/dev/null; then
        xterm -e $1
    else
        notify-send --app-name="SMAPI 安装程序" --urgency=critical "未找到可用的终端模拟器。请手动打开终端，然后运行当前目录中的“install on Linux.sh”。"
    fi
}

cd "`dirname "$0"`"
if [ -t 0 ]; then
    ./internal/linux/SMAPI.Installer
else
    open_in_terminal ./internal/linux/SMAPI.Installer
fi
"##;

const MACOS_INSTALL_SCRIPT: &str = r##"#!/usr/bin/env bash

# LMM：在“终端”窗口中启动官方 SMAPI 安装程序。
cd "`dirname "$0"`"

xattr -r -d com.apple.quarantine internal
internal/macOS/SMAPI.Installer
"##;

#[cfg(target_os = "windows")]
fn installer_script_name() -> &'static str {
    "install on Windows.bat"
}

#[cfg(target_os = "macos")]
fn installer_script_name() -> &'static str {
    "install on macOS.command"
}

#[cfg(all(unix, not(target_os = "macos")))]
fn installer_script_name() -> &'static str {
    "install on Linux.sh"
}

#[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
fn installer_script_name() -> &'static str {
    ""
}

fn find_installer_script(extract_root: &Path) -> Option<PathBuf> {
    let name = installer_script_name();
    if name.is_empty() {
        return None;
    }

    let direct = extract_root.join(name);
    if direct.is_file() {
        return Some(direct);
    }

    // 官方压缩包会先包一层 “SMAPI x.y.z installer” 目录。
    fs::read_dir(extract_root)
        .ok()?
        .flatten()
        .find_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let candidate = path.join(name);
            candidate.is_file().then_some(candidate)
        })
}

#[cfg(target_os = "windows")]
fn launch_installer(script: &Path) -> io::Result<Child> {
    use std::os::windows::process::CommandExt;

    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let parent = script
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "安装脚本缺少所在目录"))?;
    let file_name = script
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "安装脚本缺少文件名"))?;

    // 让安装脚本在自己的新控制台窗口中运行，不静默安装，也不向其传递参数。
    Command::new("cmd")
        .arg("/C")
        .arg("call")
        .arg(file_name)
        .current_dir(parent)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
}

#[cfg(target_os = "macos")]
fn launch_installer(script: &Path) -> io::Result<Child> {
    // 使用 `open` 让 .command 脚本在“终端”窗口中运行。
    Command::new("open").arg(script).spawn()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch_installer(script: &Path) -> io::Result<Child> {
    // 官方脚本会在非终端环境下自行寻找终端模拟器并打开安装窗口。
    Command::new("bash").arg(script).spawn()
}

#[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
fn launch_installer(_script: &Path) -> io::Result<Child> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "当前平台不受 SMAPI 安装脚本支持",
    ))
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::SystemTime,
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
                "lmm-installer-test-{}-{label}-{nonce}-{}",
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

    fn write_fake_archive(archive_path: &Path, version: &str) {
        let file = fs::File::create(archive_path).expect("create test archive");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let folder = format!("SMAPI {version} installer");
        writer
            .start_file(format!("{folder}/{}", installer_script_name()), options)
            .expect("write script entry");
        writer.write_all(b"echo installer").expect("write script");
        writer
            .start_file(format!("{folder}/internal/data.txt"), options)
            .expect("write data entry");
        writer.write_all(b"payload").expect("write data");
        writer.finish().expect("finish archive");
    }

    #[test]
    fn official_download_link_is_parsed_from_smapi_page() {
        let html = r#"
            <a href="https://smapi.io/news">News</a>
            <a href="https://github.com/Pathoschild/SMAPI/releases/download/4.5.2/SMAPI-4.5.2-installer.zip">Download SMAPI 4.5.2</a>
        "#;
        assert_eq!(
            parse_installer_download(html),
            Some(InstallerDownload {
                version: "4.5.2".to_owned(),
                url: "https://github.com/Pathoschild/SMAPI/releases/download/4.5.2/SMAPI-4.5.2-installer.zip".to_owned(),
            })
        );
    }

    #[test]
    fn non_official_or_mismatched_links_are_rejected() {
        let html = r#"
            <a href="https://example.com/Pathoschild/SMAPI/releases/download/9.9.9/SMAPI-9.9.9-installer.zip">fake</a>
            <a href="https://github.com/SomeoneElse/SMAPI/releases/download/9.9.9/SMAPI-9.9.9-installer.zip">fake</a>
            <a href="https://github.com/Pathoschild/SMAPI/releases/download/4.5.2/other.zip">wrong file</a>
            <a href="https://github.com/Pathoschild/SMAPI/releases/download/4.5.2/SMAPI-4.5.1-installer.zip">mismatch</a>
        "#;
        assert_eq!(parse_installer_download(html), None);
    }

    #[test]
    fn archive_is_extracted_and_platform_script_is_found() {
        let temp = TempDir::new("archive");
        let archive_path = temp.0.join("SMAPI-test.zip");
        write_fake_archive(&archive_path, "9.9.9");
        let script_name = installer_script_name();

        let destination = temp.0.join("extracted");
        extract_archive(&archive_path, &destination).expect("extract archive");
        let script = find_installer_script(&destination).expect("find installer script");
        assert_eq!(
            script.file_name().and_then(|name| name.to_str()),
            Some(script_name)
        );
        assert_eq!(
            fs::read_to_string(destination.join("SMAPI 9.9.9 installer/internal/data.txt"))
                .expect("read extracted data"),
            "payload"
        );
    }

    #[test]
    fn stale_installer_directories_are_removed() {
        let temp = TempDir::new("cleanup");
        let old_dir = temp.0.join("old-run");
        let fresh_dir = temp.0.join("fresh-run");
        fs::create_dir_all(&old_dir).expect("create old dir");
        fs::create_dir_all(&fresh_dir).expect("create fresh dir");
        // 当前时钟下 max_age=0 会让两个目录都过期，验证清理只操作目标根目录。
        cleanup_older_than(&temp.0, Duration::from_secs(0));
        assert!(!old_dir.exists());
        assert!(!fresh_dir.exists());
        let untouched = temp.0.join("outside.txt");
        fs::write(&untouched, b"keep").expect("write outside file");
        cleanup_older_than(&temp.0, Duration::from_secs(0));
        assert!(untouched.is_file());
    }

    #[test]
    fn localized_scripts_keep_installer_logic_and_include_chinese_prompts() {
        let temp = TempDir::new("localized-scripts");
        localize_installer_scripts(&temp.0).expect("write localized scripts");

        let windows = fs::read_to_string(temp.0.join("install on Windows.bat"))
            .expect("read localized Windows script");
        assert!(windows.starts_with("@echo off\r\n"));
        assert!(windows.is_ascii());
        assert!(windows.contains("install on Windows.ps1"));
        assert!(windows.contains("\r\n"));

        let powershell = fs::read_to_string(temp.0.join("install on Windows.ps1"))
            .expect("read localized Windows helper");
        assert!(powershell.starts_with('\u{feff}'));
        assert!(powershell.contains("安装程序不能直接从压缩包内运行"));
        assert!(powershell.contains("SMAPI.Installer.dll"));
        assert!(powershell.contains("SMAPI.Installer.exe"));
        assert!(powershell.contains("Read-Host"));

        let linux = fs::read_to_string(temp.0.join("install on Linux.sh"))
            .expect("read localized Linux script");
        assert!(linux.starts_with("#!/usr/bin/env bash\n"));
        assert!(linux.contains("未找到可用的终端模拟器"));
        assert!(linux.contains("./internal/linux/SMAPI.Installer"));

        let macos = fs::read_to_string(temp.0.join("install on macOS.command"))
            .expect("read localized macOS script");
        assert!(macos.starts_with("#!/usr/bin/env bash\n"));
        assert!(macos.contains("xattr -r -d com.apple.quarantine internal"));
        assert!(macos.contains("internal/macOS/SMAPI.Installer"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn localized_windows_script_runs_and_prints_chinese_missing_file_prompt() {
        use std::{os::windows::process::CommandExt, process::Stdio};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let test_dir = env::current_dir()
            .expect("current dir")
            .join("target")
            .join(format!(
                "lmm-localized-batch-{}-{nonce}",
                NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&test_dir).expect("create batch test dir");
        localize_installer_scripts(&test_dir).expect("write localized scripts");

        let mut child = Command::new("cmd")
            .arg("/C")
            .arg("call")
            .arg("install on Windows.bat")
            .current_dir(&test_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000)
            .spawn()
            .expect("spawn localized batch");
        child
            .stdin
            .take()
            .expect("batch stdin")
            .write_all(b"echo.\r\n")
            .expect("answer pause prompt");
        let output = child.wait_with_output().expect("wait for localized batch");
        let _ = fs::remove_dir_all(&test_dir);

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "unexpected batch result: stdout={stdout:?}, stderr={stderr:?}"
        );
        assert!(stderr.is_empty(), "unexpected stderr: {stderr:?}");
        assert!(
            stdout.contains("安装文件不完整"),
            "missing Chinese prompt in stdout: {stdout:?}"
        );
        assert!(
            stdout.contains("SMAPI.Installer.dll"),
            "missing missing-file path in stdout: {stdout:?}"
        );
    }

    #[test]
    fn cached_archive_is_extracted_and_reused_without_downloading() {
        let temp = TempDir::new("cache-reuse");
        let base = temp.0.join(MANAGER_DIR_NAME);
        fs::create_dir_all(&base).expect("create manager dir");
        write_fake_archive(&base.join("SMAPI-9.9.9-installer.zip"), "9.9.9");

        let (sender, _receiver) = mpsc::channel();
        let prepared = prepare_installer(&sender, &base).expect("prepare cached archive");
        assert_eq!(prepared.version, "9.9.9");
        assert_eq!(
            prepared
                .script
                .parent()
                .and_then(|dir| dir.file_name())
                .and_then(|name| name.to_str()),
            Some("SMAPI-9.9.9")
        );
        assert!(prepared.script.is_file());
        assert!(base.join("SMAPI-9.9.9").is_dir());
        let script_text =
            fs::read_to_string(&prepared.script).expect("read localized cached script");
        #[cfg(target_os = "windows")]
        assert!(script_text.contains("install on Windows.ps1"));
        #[cfg(target_os = "macos")]
        assert!(script_text.contains("internal/macOS/SMAPI.Installer"));
        #[cfg(all(unix, not(target_os = "macos")))]
        assert!(script_text.contains("./internal/linux/SMAPI.Installer"));
        let remaining_work_entries = fs::read_dir(base.join(WORK_DIR_NAME))
            .map(|entries| entries.count())
            .unwrap_or(0);
        assert_eq!(remaining_work_entries, 0);

        // 已解压缓存命中时既不访问网络，也不需要再发送进度事件。
        let (closed_sender, closed_receiver) = mpsc::channel();
        drop(closed_receiver);
        let reused =
            prepare_installer(&closed_sender, &base).expect("reuse already extracted installer");
        assert_eq!(reused, prepared);
    }

    #[test]
    fn extracted_cache_chooses_the_numeric_latest_version() {
        let temp = TempDir::new("cache-version");
        let base = temp.0.join(MANAGER_DIR_NAME);
        for version in ["4.5.2", "4.10.0"] {
            let dir = base.join(format!("SMAPI-{version}"));
            fs::create_dir_all(&dir).expect("create cached version dir");
            fs::write(dir.join(installer_script_name()), b"cached").expect("write script");
        }
        let cached = find_extracted_cache(&base).expect("find cached installer");
        assert_eq!(cached.version, "4.10.0");
    }

    #[test]
    fn manager_guide_is_created_once_and_not_overwritten() {
        let temp = TempDir::new("guide");
        ensure_guide(&temp.0).expect("create guide");
        let guide_path = temp.0.join(GUIDE_FILE_NAME);
        let original = fs::read_to_string(&guide_path).expect("read guide");
        assert!(original.contains("LMManager 使用说明"));
        assert!(original.contains("输入 1 并按回车：安装 SMAPI"));
        assert!(original.contains("输入 2 并按回车：卸载 SMAPI"));

        fs::write(&guide_path, "用户修改后的说明").expect("edit guide");
        ensure_guide(&temp.0).expect("guide already exists");
        assert_eq!(
            fs::read_to_string(&guide_path).expect("read edited guide"),
            "用户修改后的说明"
        );
    }

    /// 手动验证真实官网下载与解压流程；不会启动安装器，也不会修改游戏目录。
    #[test]
    #[ignore = "requires network access"]
    fn live_official_installer_downloads_and_extracts() {
        let sender_channel = mpsc::channel();
        let download = resolve_latest_download().expect("resolve official SMAPI download");
        assert!(!download.version.is_empty());
        assert!(download.url.starts_with(RELEASE_PREFIX));

        let temp = TempDir::new("live-download");
        let archive_path = temp.0.join("SMAPI-installer.zip");
        download_archive(&sender_channel.0, &download, &archive_path)
            .expect("download official SMAPI installer");
        assert!(archive_path.metadata().expect("archive metadata").len() > 1_000_000);

        let base = temp.0.join(MANAGER_DIR_NAME);
        fs::create_dir_all(&base).expect("create manager dir");
        let prepared = install_archive_into_cache(&archive_path, &base, &download.version)
            .expect("extract and cache official SMAPI installer");
        let script = prepared.script;
        assert!(script.is_file());
        assert_eq!(
            script.file_name().and_then(|name| name.to_str()),
            Some(installer_script_name())
        );
        assert!(base.join(format!("SMAPI-{}", download.version)).is_dir());
        let localized =
            fs::read_to_string(&script).expect("read localized official installer script");
        #[cfg(target_os = "windows")]
        {
            assert!(localized.contains("install on Windows.ps1"));
            let helper = fs::read_to_string(script.with_file_name("install on Windows.ps1"))
                .expect("read localized PowerShell helper");
            assert!(helper.contains("SMAPI.Installer.exe"));
            assert!(helper.contains("安装文件不完整"));
        }
        #[cfg(not(target_os = "windows"))]
        assert!(localized.contains("SMAPI.Installer"));
    }

    /// 手动验证 Windows 批处理能通过 `cmd /C call` 启动；测试脚本只会写入临时标记文件。
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "launches a short-lived console window"]
    fn windows_script_launch_runs_the_selected_batch_file() {
        let temp = TempDir::new("launch-script");
        let script = temp.0.join(installer_script_name());
        fs::write(
            &script,
            "@echo off\r\necho launched>\"%~dp0launched.txt\"\r\n",
        )
        .expect("write test batch file");

        let mut child = launch_installer(&script).expect("launch test batch file");
        let status = child.wait().expect("wait for test batch file");
        assert!(status.success());
        assert_eq!(
            fs::read_to_string(temp.0.join("launched.txt"))
                .expect("read launch marker")
                .trim(),
            "launched"
        );
    }
}
