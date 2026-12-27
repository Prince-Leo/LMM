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

/// 在后台线程中从官网获取最新安装包、解压并启动当前平台的交互式安装脚本。
pub fn spawn_smapi_installer() -> Receiver<InstallerEvent> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = run_installer(&sender);
        let _ = sender.send(InstallerEvent::Finished(result));
    });
    receiver
}

/// 清理上次异常退出遗留的临时安装包目录，避免长期占用临时空间。
pub fn cleanup_stale_installer_dirs() {
    cleanup_older_than(&installer_root(), STALE_INSTALLER_AGE);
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
    if !send_progress(sender, InstallerProgress::Resolving) {
        return Err("安装任务已取消。".to_owned());
    }
    let download = resolve_latest_download()?;
    if !send_progress(sender, InstallerProgress::Resolving) {
        return Err("安装任务已取消。".to_owned());
    }
    let run_dir = create_run_dir()?;

    let result = download_extract_and_launch(sender, &download, &run_dir);
    match result {
        Ok((child, script)) => {
            attach_cleanup(child, run_dir);
            Ok(InstallerOutcome {
                version: download.version,
                script,
            })
        }
        Err(error) => {
            let _ = fs::remove_dir_all(run_dir);
            Err(error)
        }
    }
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

fn download_extract_and_launch(
    sender: &Sender<InstallerEvent>,
    download: &InstallerDownload,
    run_dir: &Path,
) -> Result<(Child, String), String> {
    let archive_path = run_dir.join("SMAPI-installer.zip");
    let extract_dir = run_dir.join("extracted");
    fs::create_dir_all(&extract_dir).map_err(|error| format!("无法创建临时目录：{error}"))?;

    download_archive(sender, download, &archive_path)?;
    if !send_progress(
        sender,
        InstallerProgress::Extracting {
            version: download.version.clone(),
        },
    ) {
        return Err("安装任务已取消。".to_owned());
    }
    extract_archive(&archive_path, &extract_dir)?;
    let script_path = find_installer_script(&extract_dir)
        .ok_or_else(|| "SMAPI 压缩包中未找到当前平台的安装脚本。".to_owned())?;

    if !send_progress(
        sender,
        InstallerProgress::Launching {
            version: download.version.clone(),
        },
    ) {
        return Err("安装任务已取消。".to_owned());
    }
    let child = launch_installer(&script_path)
        .map_err(|error| format!("无法启动 SMAPI 安装程序：{error}"))?;
    Ok((child, installer_script_name().to_owned()))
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

/// 安装器解压位置不能位于 `%TEMP%` 下：官方 Windows 脚本会把任何包含
/// `%TEMP%` 的安装器路径误判成“仍在 zip 压缩包内运行”。
#[cfg(target_os = "windows")]
fn installer_root() -> PathBuf {
    let base = env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local"))
        })
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("LMM").join("smapi-installer")
}

#[cfg(target_os = "linux")]
fn installer_root() -> PathBuf {
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("LMM").join("smapi-installer")
}

#[cfg(target_os = "macos")]
fn installer_root() -> PathBuf {
    let base = env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library").join("Caches"))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("LMM").join("smapi-installer")
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn installer_root() -> PathBuf {
    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("LMM")
        .join("smapi-installer")
}

fn create_run_dir() -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let run_dir = installer_root().join(format!("run-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&run_dir).map_err(|error| format!("无法创建安装工作目录：{error}"))?;
    Ok(run_dir)
}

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

#[cfg(target_os = "windows")]
fn attach_cleanup(mut child: Child, run_dir: PathBuf) {
    // 脚本窗口会等待内部安装器退出；等它结束后再删除本次下载/解压的临时文件。
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = fs::remove_dir_all(run_dir);
    });
}

#[cfg(not(target_os = "windows"))]
fn attach_cleanup(child: Child, _run_dir: PathBuf) {
    // Linux/macOS 的启动脚本可能立刻返回，实际安装器仍在终端窗口运行。
    // 这里不立即删除目录，留给下次启动时的过期清理处理。
    drop(child);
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
        let file = fs::File::create(&archive_path).expect("create test archive");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let script_name = installer_script_name();
        writer
            .start_file(format!("SMAPI 9.9.9 installer/{script_name}"), options)
            .expect("write script entry");
        writer.write_all(b"echo installer").expect("write script");
        writer
            .start_file("SMAPI 9.9.9 installer/internal/data.txt", options)
            .expect("write data entry");
        writer.write_all(b"payload").expect("write data");
        writer.finish().expect("finish archive");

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

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_installer_work_dir_is_outside_temp_for_the_official_script() {
        let root = installer_root();
        let temp = env::temp_dir();
        let root_text = root.to_string_lossy().replace('/', "\\").to_lowercase();
        let temp_text = temp
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();

        assert_eq!(
            root.file_name().and_then(|name| name.to_str()),
            Some("smapi-installer")
        );
        assert!(
            !root_text.contains(&temp_text),
            "installer root must not contain TEMP: root={root_text}, temp={temp_text}"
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
        let extract_dir = temp.0.join("extracted");
        download_archive(&sender_channel.0, &download, &archive_path)
            .expect("download official SMAPI installer");
        assert!(archive_path.metadata().expect("archive metadata").len() > 1_000_000);

        extract_archive(&archive_path, &extract_dir).expect("extract official SMAPI installer");
        let script = find_installer_script(&extract_dir).expect("find platform installer script");
        assert_eq!(
            script.file_name().and_then(|name| name.to_str()),
            Some(installer_script_name())
        );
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
