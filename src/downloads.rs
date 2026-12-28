use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Id, Label, Layout, Margin, Rect, RichText,
    ScrollArea, Sense, Stroke, TextWrapMode, Ui, UiBuilder, pos2, vec2,
};
use serde::Deserialize;
use url::Url;

use crate::{
    app::{ButtonKind, action_button, pill_badge, settings_card_frame},
    browse::small_button,
    config,
    icons::{self, NavIcon},
    mods::ModManager,
    nxm::{self, NxmLink},
    theme,
};

const API_BASE: &str = "https://api.nexusmods.com/v1";
const STARDEW_DOMAIN: &str = "stardewvalley";
const MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const GO_SETTINGS_BUTTON_ID: &str = "download_go_settings_button";
const REGISTER_PROTOCOL_BUTTON_ID: &str = "download_register_nxm_button";
const RESTORE_PROTOCOL_BUTTON_ID: &str = "download_restore_nxm_button";
const OPEN_FOLDER_BUTTON_ID: &str = "download_open_folder_button";

#[derive(Debug, Clone, Deserialize)]
struct NexusFileInfo {
    #[serde(default)]
    name: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    size_in_bytes: Option<u64>,
}

impl NexusFileInfo {
    fn total_bytes(&self) -> Option<u64> {
        self.size_in_bytes
            .filter(|size| *size > 0)
            .or_else(|| (self.size > 0).then(|| self.size.saturating_mul(1024)))
    }
}

#[derive(Debug, Deserialize)]
struct DownloadLink {
    #[serde(rename = "URI", alias = "uri")]
    uri: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum DownloadLinksResponse {
    List(Vec<DownloadLink>),
    Wrapped { download_links: Vec<DownloadLink> },
}

impl DownloadLinksResponse {
    fn into_links(self) -> Vec<DownloadLink> {
        match self {
            Self::List(links) => links,
            Self::Wrapped { download_links } => download_links,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadStatus {
    Queued,
    Resolving,
    Downloading,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    fn badge_style(self) -> (&'static str, Color32, Color32, Color32) {
        match self {
            Self::Queued => (
                "等待中",
                theme::ACCENT,
                Color32::from_rgb(240, 238, 255),
                Color32::from_rgb(132, 117, 250),
            ),
            Self::Resolving => (
                "解析链接",
                theme::ACCENT,
                Color32::from_rgb(240, 238, 255),
                Color32::from_rgb(132, 117, 250),
            ),
            Self::Downloading => (
                "下载中",
                theme::ACCENT,
                Color32::from_rgb(240, 238, 255),
                theme::ACCENT,
            ),
            Self::Cancelling => (
                "正在取消",
                theme::WARNING,
                Color32::from_rgb(255, 243, 224),
                Color32::from_rgb(221, 152, 58),
            ),
            Self::Completed => (
                "已完成",
                theme::SUCCESS,
                Color32::from_rgb(232, 247, 241),
                Color32::from_rgb(34, 166, 123),
            ),
            Self::Failed => (
                "失败",
                theme::DANGER,
                Color32::from_rgb(253, 236, 237),
                Color32::from_rgb(220, 104, 110),
            ),
            Self::Cancelled => (
                "已取消",
                theme::WARNING,
                Color32::from_rgb(255, 243, 224),
                Color32::from_rgb(221, 152, 58),
            ),
        }
    }
}

struct DownloadTask {
    id: u64,
    link: NxmLink,
    title: String,
    file_name: String,
    total_bytes: Option<u64>,
    received: u64,
    status: DownloadStatus,
    error: Option<String>,
    final_path: Option<PathBuf>,
    cancel: Option<Arc<AtomicBool>>,
}

#[derive(Debug)]
struct DownloadJob {
    id: u64,
    link: NxmLink,
    key: Option<String>,
    downloads_dir: PathBuf,
    cancel: Arc<AtomicBool>,
    sender: Sender<DownloadEvent>,
}

#[derive(Debug)]
enum DownloadEvent {
    Metadata {
        id: u64,
        title: String,
        file_name: String,
        total_bytes: Option<u64>,
    },
    Progress {
        id: u64,
        received: u64,
        total: Option<u64>,
    },
    Finished {
        id: u64,
        result: Result<PathBuf, JobFailure>,
    },
}

#[derive(Debug)]
enum JobFailure {
    Cancelled,
    Message(String),
}

impl From<String> for JobFailure {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadAction {
    None,
    GoSettings,
    RegisterProtocol,
    RestoreProtocol,
    OpenFolder,
    Cancel(u64),
    Retry(u64),
    Remove(u64),
}

pub struct DownloadManager {
    tasks: Vec<DownloadTask>,
    queue: VecDeque<u64>,
    active: Option<u64>,
    next_id: u64,
    event_tx: Sender<DownloadEvent>,
    event_rx: Receiver<DownloadEvent>,
    notice: Option<(String, Color32)>,
    handler: Option<nxm::NxmHandlerInfo>,
}

impl Default for DownloadManager {
    fn default() -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            tasks: Vec::new(),
            queue: VecDeque::new(),
            active: None,
            next_id: 1,
            event_tx,
            event_rx,
            notice: None,
            handler: None,
        }
    }
}

impl DownloadManager {
    /// 接收新的 NXM 链接并推进下载任务；返回 `true` 表示收到了新的 NXM 请求。
    pub fn pump(&mut self, ctx: &egui::Context, key: Option<&str>) -> bool {
        let links = nxm::take_pending_links();
        let received = !links.is_empty();
        for raw in links {
            self.accept_link(&raw);
        }
        self.drain_events();
        self.start_next(key);
        if self.active.is_some() || !self.queue.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        received
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        key: Option<&str>,
        imports: &mut ModManager,
    ) -> bool {
        if self.handler.is_none() {
            self.handler = Some(nxm::current_handler());
        }
        let handler = self.handler.clone().unwrap_or_default();
        let pending_first = imports.has_pending_imports();
        paint_background(ui, rect);

        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 24.0 } else { 40.0 };
        let top_padding = if compact { 24.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0).clamp(360.0, 900.0);
        let container = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top() + top_padding),
            vec2(width, rect.height() - top_padding - 18.0),
        );
        let mut action = DownloadAction::None;
        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(container)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                ui.set_width(width);
                let _ = ScrollArea::vertical()
                    .id_salt("downloads_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("下载")
                                .font(theme::bold(30.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("通过 Nexus 的 NXM 链接下载星露谷模组。")
                                .font(theme::regular(14.0))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(if compact { 14.0 } else { 20.0 });

                        if key.is_none() {
                            missing_key_notice(ui, &mut action, compact);
                            ui.add_space(12.0);
                        }
                        if let Some((notice, color)) = &self.notice {
                            status_line(ui, notice, *color);
                            ui.add_space(10.0);
                        }
                        protocol_card(ui, &handler, compact, &mut action);
                        ui.add_space(16.0);
                        if pending_first {
                            imports.show_pending_imports(ui, compact);
                            ui.add_space(16.0);
                        }
                        tasks_header(ui, self.tasks.len(), &mut action);
                        ui.add_space(10.0);
                        if self.tasks.is_empty() {
                            empty_card(ui, compact);
                        } else {
                            for task in self.tasks.iter().rev() {
                                task_card(ui, task, compact, &mut action);
                                ui.add_space(12.0);
                            }
                        }
                        if !pending_first {
                            ui.add_space(18.0);
                            imports.show_pending_imports(ui, compact);
                            ui.add_space(6.0);
                        }
                    });
            },
        );
        let go_settings = matches!(action, DownloadAction::GoSettings);
        let _ = self.handle_action(action, ui.ctx(), key);
        go_settings
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.event_rx.try_recv() {
            self.apply_event(event);
        }
    }

    fn apply_event(&mut self, event: DownloadEvent) {
        match event {
            DownloadEvent::Metadata {
                id,
                title,
                file_name,
                total_bytes,
            } => {
                if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
                    task.title = title;
                    task.file_name = file_name;
                    task.total_bytes = total_bytes;
                    if task.status == DownloadStatus::Resolving {
                        task.status = DownloadStatus::Downloading;
                    }
                }
            }
            DownloadEvent::Progress {
                id,
                received,
                total,
            } => {
                if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
                    task.received = received;
                    if total.is_some() {
                        task.total_bytes = total;
                    }
                }
            }
            DownloadEvent::Finished { id, result } => {
                if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
                    task.cancel = None;
                    match result {
                        Ok(path) => {
                            if let Some(total) = task.total_bytes {
                                task.received = total;
                            }
                            task.status = DownloadStatus::Completed;
                            task.final_path = Some(path);
                            task.error = None;
                        }
                        Err(JobFailure::Cancelled) => {
                            task.status = DownloadStatus::Cancelled;
                            task.error = None;
                        }
                        Err(JobFailure::Message(message)) => {
                            task.status = DownloadStatus::Failed;
                            task.error = Some(message);
                        }
                    }
                }
                if self.active == Some(id) {
                    self.active = None;
                }
            }
        }
    }

    fn accept_link(&mut self, raw: &str) {
        let link = match NxmLink::parse(raw) {
            Ok(link) => link,
            Err(message) => {
                self.notice = Some((message, theme::DANGER));
                return;
            }
        };
        if self.tasks.iter().any(|task| {
            task.link.mod_id == link.mod_id
                && task.link.file_id == link.file_id
                && matches!(
                    task.status,
                    DownloadStatus::Queued
                        | DownloadStatus::Resolving
                        | DownloadStatus::Downloading
                        | DownloadStatus::Cancelling
                        | DownloadStatus::Completed
                )
        }) {
            self.notice = Some((
                "这个文件已经在下载列表中或已下载完成。".to_owned(),
                theme::WARNING,
            ));
            return;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let expired = link.is_expired();
        self.tasks.push(DownloadTask {
            id,
            title: format!("模组 #{}", link.mod_id),
            file_name: format!("文件 #{}", link.file_id),
            link,
            total_bytes: None,
            received: 0,
            status: if expired {
                DownloadStatus::Failed
            } else {
                DownloadStatus::Queued
            },
            error: expired.then(|| {
                "NXM 下载授权已过期，请回到 Nexus 文件页重新点击“Mod manager download”。".to_owned()
            }),
            final_path: None,
            cancel: None,
        });
        if expired {
            self.notice = Some((
                "NXM 下载授权已过期，请重新在 Nexus 文件页点击“Mod manager download”。".to_owned(),
                theme::DANGER,
            ));
        } else {
            self.queue.push_back(id);
            self.notice = None;
        }
    }

    fn start_next(&mut self, key: Option<&str>) {
        while self.active.is_none() {
            let Some(id) = self.queue.pop_front() else {
                break;
            };
            let Some(index) = self.tasks.iter().position(|task| task.id == id) else {
                continue;
            };
            if self.tasks[index].status != DownloadStatus::Queued {
                continue;
            }
            let downloads_dir = match config::ensure_downloads_dir() {
                Ok(directory) => directory,
                Err(error) => {
                    self.tasks[index].status = DownloadStatus::Failed;
                    self.tasks[index].error = Some(error);
                    continue;
                }
            };
            let cancel = Arc::new(AtomicBool::new(false));
            self.tasks[index].status = DownloadStatus::Resolving;
            self.tasks[index].error = None;
            self.tasks[index].received = 0;
            self.tasks[index].final_path = None;
            self.tasks[index].cancel = Some(cancel.clone());
            let job = DownloadJob {
                id,
                link: self.tasks[index].link.clone(),
                key: key.map(str::to_owned),
                downloads_dir,
                cancel,
                sender: self.event_tx.clone(),
            };
            self.active = Some(id);
            thread::spawn(move || {
                let result = run_download_job(&job);
                let _ = job
                    .sender
                    .send(DownloadEvent::Finished { id: job.id, result });
            });
        }
    }

    fn cancel_task(&mut self, id: u64) {
        let mut remove_from_queue = false;
        let mut flag = None;
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            match task.status {
                DownloadStatus::Queued => {
                    task.status = DownloadStatus::Cancelled;
                    remove_from_queue = true;
                }
                DownloadStatus::Resolving | DownloadStatus::Downloading => {
                    task.status = DownloadStatus::Cancelling;
                    flag = task.cancel.clone();
                }
                _ => {}
            }
        }
        if remove_from_queue {
            self.queue.retain(|queued| *queued != id);
        }
        if let Some(flag) = flag {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn retry_task(&mut self, id: u64) {
        let mut queued = false;
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id)
            && matches!(
                task.status,
                DownloadStatus::Failed | DownloadStatus::Cancelled
            )
        {
            task.status = DownloadStatus::Queued;
            task.error = None;
            task.received = 0;
            task.final_path = None;
            task.cancel = None;
            queued = true;
        }
        if queued {
            if !self.queue.contains(&id) {
                self.queue.push_back(id);
            }
            self.notice = None;
        }
    }

    fn remove_task(&mut self, id: u64) {
        let removable = self
            .tasks
            .iter()
            .find(|task| task.id == id)
            .is_some_and(|task| {
                matches!(
                    task.status,
                    DownloadStatus::Completed | DownloadStatus::Failed | DownloadStatus::Cancelled
                )
            });
        if removable {
            self.tasks.retain(|task| task.id != id);
            self.queue.retain(|queued| *queued != id);
        }
    }

    fn handle_action(
        &mut self,
        action: DownloadAction,
        ctx: &egui::Context,
        key: Option<&str>,
    ) -> bool {
        let mut go_settings = false;
        match action {
            DownloadAction::None => {}
            DownloadAction::GoSettings => go_settings = true,
            DownloadAction::RegisterProtocol => match nxm::register_lmm_handler() {
                Ok(()) => {
                    self.handler = Some(nxm::current_handler());
                    self.notice = Some((
                        "已启用 LMM 接收 nxm:// 链接。回到 Nexus 文件页点击“Mod manager download”即可。"
                            .to_owned(),
                        theme::SUCCESS,
                    ));
                }
                Err(error) => {
                    self.notice = Some((error, theme::DANGER));
                }
            },
            DownloadAction::RestoreProtocol => match nxm::restore_previous_handler() {
                Ok(()) => {
                    self.handler = Some(nxm::current_handler());
                    self.notice =
                        Some(("已恢复之前的 nxm:// 处理程序。".to_owned(), theme::SUCCESS));
                }
                Err(error) => {
                    self.notice = Some((error, theme::DANGER));
                }
            },
            DownloadAction::OpenFolder => match open_downloads_folder() {
                Ok(()) => {}
                Err(error) => self.notice = Some((error, theme::DANGER)),
            },
            DownloadAction::Cancel(id) => self.cancel_task(id),
            DownloadAction::Retry(id) => self.retry_task(id),
            DownloadAction::Remove(id) => self.remove_task(id),
        }
        self.start_next(key);
        ctx.request_repaint();
        go_settings
    }
}

fn run_download_job(job: &DownloadJob) -> Result<PathBuf, JobFailure> {
    if job.cancel.load(Ordering::Relaxed) {
        return Err(JobFailure::Cancelled);
    }
    let Some(key) = job.key.as_deref() else {
        return Err(JobFailure::Message(
            "尚未配置 Nexus API Key，请先前往“设置”页配置后再重试。".to_owned(),
        ));
    };
    if job.link.is_expired() {
        return Err(JobFailure::Message(
            "NXM 下载授权已过期，请回到 Nexus 文件页重新点击“Mod manager download”。".to_owned(),
        ));
    }
    let file_info = fetch_file_info(&job.link, key)?;
    if job.cancel.load(Ordering::Relaxed) {
        return Err(JobFailure::Cancelled);
    }
    let links = fetch_download_links(&job.link, key)?;
    if job.cancel.load(Ordering::Relaxed) {
        return Err(JobFailure::Cancelled);
    }
    let title = {
        let name = file_info.name.trim();
        if name.is_empty() {
            format!("模组 #{}", job.link.mod_id)
        } else {
            name.to_owned()
        }
    };
    let file_name = safe_file_name(&file_info.file_name, &job.link);
    let total_bytes = file_info.total_bytes();
    let _ = job.sender.send(DownloadEvent::Metadata {
        id: job.id,
        title,
        file_name: file_name.clone(),
        total_bytes,
    });
    let _ = job.sender.send(DownloadEvent::Progress {
        id: job.id,
        received: 0,
        total: total_bytes,
    });
    let uris = https_download_uris(&links);
    if uris.is_empty() {
        return Err(JobFailure::Message(
            "Nexus 未返回可用的 HTTPS 下载地址。".to_owned(),
        ));
    }
    let final_path = unique_download_path(&job.downloads_dir, &file_name);
    let part_path = job
        .downloads_dir
        .join(format!(".lmm-{}-{}.part", job.id, job.link.file_id));
    let result = download_from_mirrors(&uris, &part_path, &job.cancel, |uri| {
        download_to_path(
            uri,
            &part_path,
            total_bytes,
            &job.cancel,
            &mut |received, total| {
                let _ = job.sender.send(DownloadEvent::Progress {
                    id: job.id,
                    received,
                    total,
                });
            },
        )
    });
    match result {
        Ok(()) => {
            if let Err(error) = fs::rename(&part_path, &final_path) {
                let _ = fs::remove_file(&part_path);
                return Err(JobFailure::Message(format!("无法保存下载文件：{error}")));
            }
            Ok(final_path)
        }
        Err(error) => {
            let _ = fs::remove_file(&part_path);
            Err(error)
        }
    }
}

/// Nexus 的下载地址可能把文件名中的空格保留为原始字符。ureq 的 URI 解析器
/// 会拒绝它们，所以先用 url 解析并编码，再交给 HTTP 客户端。
fn normalize_download_uri(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return None;
    }
    Some(url.to_string())
}

fn https_download_uris(links: &[DownloadLink]) -> Vec<String> {
    let mut uris = Vec::new();
    for link in links {
        let Some(uri) = normalize_download_uri(&link.uri) else {
            continue;
        };
        if !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    uris
}

fn download_from_mirrors(
    uris: &[String],
    part_path: &Path,
    cancel: &AtomicBool,
    mut attempt: impl FnMut(&str) -> Result<(), JobFailure>,
) -> Result<(), JobFailure> {
    let mut failures = Vec::new();
    for uri in uris {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(part_path);
            return Err(JobFailure::Cancelled);
        }
        let _ = fs::remove_file(part_path);
        match attempt(uri) {
            Ok(()) => return Ok(()),
            Err(JobFailure::Cancelled) => {
                let _ = fs::remove_file(part_path);
                return Err(JobFailure::Cancelled);
            }
            Err(JobFailure::Message(message)) => {
                let _ = fs::remove_file(part_path);
                let host = Url::parse(uri)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned))
                    .unwrap_or_else(|| "下载服务器".to_owned());
                failures.push(format!("{host}：{message}"));
            }
        }
    }
    let message = match failures.as_slice() {
        [] => "Nexus 未返回可用的 HTTPS 下载地址。".to_owned(),
        [only] => only.clone(),
        _ => format!(
            "{} 个下载地址均失败：{}",
            failures.len(),
            failures.join("；")
        ),
    };
    Err(JobFailure::Message(message))
}

fn fetch_file_info(link: &NxmLink, key: &str) -> Result<NexusFileInfo, JobFailure> {
    let url = format!(
        "{API_BASE}/games/{STARDEW_DOMAIN}/mods/{}/files/{}.json",
        link.mod_id, link.file_id
    );
    let mut response = http_agent()
        .get(&url)
        .header("apikey", key)
        .header("Accept", "application/json")
        .call()
        .map_err(|error| JobFailure::Message(api_error("读取文件信息", error)))?;
    let body = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_string()
        .map_err(|error| JobFailure::Message(format!("读取文件信息失败：{error}")))?;
    serde_json::from_str(&body)
        .map_err(|error| JobFailure::Message(format!("解析文件信息失败：{error}")))
}

fn fetch_download_links(link: &NxmLink, key: &str) -> Result<Vec<DownloadLink>, JobFailure> {
    let mut url = Url::parse(&format!(
        "{API_BASE}/games/{STARDEW_DOMAIN}/mods/{}/files/{}/download_link.json",
        link.mod_id, link.file_id
    ))
    .map_err(|error| JobFailure::Message(format!("下载接口地址无效：{error}")))?;
    if let (Some(auth_key), Some(expires)) = (link.key.as_deref(), link.expires) {
        let mut query = url.query_pairs_mut();
        query.append_pair("key", auth_key);
        query.append_pair("expires", &expires.to_string());
    }
    let mut response = http_agent()
        .get(url.as_str())
        .header("apikey", key)
        .header("Accept", "application/json")
        .call()
        .map_err(|error| JobFailure::Message(download_api_error(error)))?;
    let body = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|_| JobFailure::Message("读取 Nexus 下载地址失败。".to_owned()))?;
    let response: DownloadLinksResponse = serde_json::from_str(&body)
        .map_err(|error| JobFailure::Message(format!("解析 Nexus 下载地址失败：{error}")))?;
    let links = response.into_links();
    if links.is_empty() {
        Err(JobFailure::Message(
            "Nexus 未返回可用的下载地址。".to_owned(),
        ))
    } else {
        Ok(links)
    }
}

fn download_to_path(
    uri: &str,
    path: &Path,
    fallback_total: Option<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), JobFailure> {
    if !uri.starts_with("https://") {
        return Err(JobFailure::Message(
            "Nexus 返回的下载地址不是 HTTPS 地址。".to_owned(),
        ));
    }
    let mut response = download_agent()
        .get(uri)
        .header("Accept", "application/zip,application/octet-stream,*/*")
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|error| JobFailure::Message(transfer_error(error)))?;
    stream_response_to_path(&mut response, path, fallback_total, cancel, progress)
}

fn stream_response_to_path(
    response: &mut ureq::http::Response<ureq::Body>,
    path: &Path,
    fallback_total: Option<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), JobFailure> {
    let content_length = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let total = content_length.or(fallback_total);
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD_BYTES)
        .reader();
    let mut file = File::create(path)
        .map_err(|error| JobFailure::Message(format!("无法创建下载文件：{error}")))?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut received = 0u64;
    let mut last_report: Option<Instant> = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(JobFailure::Cancelled);
        }
        let count = reader.read(&mut buffer).map_err(|error| {
            if cancel.load(Ordering::Relaxed) {
                JobFailure::Cancelled
            } else {
                JobFailure::Message(format!("下载中断：{error}"))
            }
        })?;
        if count == 0 {
            break;
        }
        file.write_all(&buffer[..count])
            .map_err(|error| JobFailure::Message(format!("写入下载文件失败：{error}")))?;
        received = received.saturating_add(count as u64);
        if last_report.is_none_or(|last| last.elapsed() >= Duration::from_millis(90)) {
            progress(received, total);
            last_report = Some(Instant::now());
        }
    }
    file.flush()
        .map_err(|error| JobFailure::Message(format!("写入下载文件失败：{error}")))?;
    if let Some(expected) = content_length
        && received != expected
    {
        return Err(JobFailure::Message(format!(
            "下载不完整：预期 {expected} 字节，实际 {received} 字节。"
        )));
    }
    progress(received, total);
    Ok(())
}

fn safe_file_name(raw: &str, link: &NxmLink) -> String {
    let raw = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = raw
        .chars()
        .filter(|character| {
            !character.is_control() && !matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']).to_owned();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        format!("mod-{}-file-{}.zip", link.mod_id, link.file_id)
    } else {
        cleaned
    }
}

fn unique_download_path(directory: &Path, file_name: &str) -> PathBuf {
    let candidate = directory.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("download");
    let extension = path.extension().and_then(|extension| extension.to_str());
    for index in 2..=9999 {
        let next = match extension {
            Some(extension) => format!("{stem} ({index}).{extension}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = directory.join(next);
        if !candidate.exists() {
            return candidate;
        }
    }
    directory.join(format!("{stem}-{}", std::process::id()))
}

fn http_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(25)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .user_agent(concat!(
            "LMM/",
            env!("CARGO_PKG_VERSION"),
            " (Stardew Valley mod manager)"
        ))
        .build()
        .into()
}

fn download_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(concat!(
            "LMM/",
            env!("CARGO_PKG_VERSION"),
            " (Stardew Valley mod manager)"
        ))
        .build()
        .into()
}

fn api_error(action: &str, error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(401) => {
            "Nexus API Key 无效或已过期，请前往“设置”页重新配置。".to_owned()
        }
        ureq::Error::StatusCode(403) => format!("Nexus 拒绝了{action}请求（HTTP 403）。"),
        ureq::Error::StatusCode(404) => "Nexus 未找到这个模组文件（HTTP 404）。".to_owned(),
        ureq::Error::StatusCode(429) => {
            "Nexus Mods 请求过于频繁（HTTP 429），请稍后重试。".to_owned()
        }
        ureq::Error::StatusCode(code) => format!("{action}失败（HTTP {code}）。"),
        _ => format!("{action}失败，请检查网络连接后重试。"),
    }
}

fn download_api_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(400) => {
            "NXM 链接无效或已过期，请回到 Nexus 文件页重新点击“Mod manager download”。".to_owned()
        }
        ureq::Error::StatusCode(401) => {
            "Nexus API Key 无效或已过期，请前往“设置”页重新配置。".to_owned()
        }
        ureq::Error::StatusCode(403) => {
            "Nexus 拒绝了下载请求。免费账户需要从 Nexus 文件页的“Mod manager download”进入，并确保当前 NXM 链接未过期。"
                .to_owned()
        }
        ureq::Error::StatusCode(404) => {
            "Nexus 未找到这个文件或下载授权已失效。".to_owned()
        }
        ureq::Error::StatusCode(429) => {
            "Nexus Mods 请求过于频繁（HTTP 429），请稍后重试。".to_owned()
        }
        ureq::Error::StatusCode(code) => format!("获取 Nexus 下载地址失败（HTTP {code}）。"),
        _ => "获取 Nexus 下载地址失败，请检查网络连接后重试。".to_owned(),
    }
}

fn transfer_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(403 | 410) => {
            "下载地址已失效，请重新在 Nexus 文件页点击“Mod manager download”。".to_owned()
        }
        ureq::Error::StatusCode(404) => "下载服务器未找到文件（HTTP 404）。".to_owned(),
        ureq::Error::StatusCode(429) => "下载服务器请求过多（HTTP 429），请稍后重试。".to_owned(),
        ureq::Error::StatusCode(code @ 500..=599) => {
            format!("下载服务器暂时不可用（HTTP {code}），请稍后重试。")
        }
        ureq::Error::StatusCode(code) => format!("下载失败（HTTP {code}）。"),
        ureq::Error::Timeout(timeout) => timeout_error(timeout),
        ureq::Error::HostNotFound => {
            "找不到下载服务器（DNS 解析失败）。请检查网络、DNS 或代理设置后重试。".to_owned()
        }
        ureq::Error::ConnectionFailed => {
            "无法连接下载服务器。请检查网络、VPN/代理或防火墙后重试。".to_owned()
        }
        ureq::Error::Io(error) => io_transfer_error(&error),
        ureq::Error::Tls(reason) => format!("无法与下载服务器建立 HTTPS 连接：{reason}。"),
        ureq::Error::NativeTls(error) => {
            format!("无法与下载服务器建立 HTTPS 连接（系统 TLS）：{error}。")
        }
        ureq::Error::TooManyRedirects => {
            "下载服务器的重定向次数过多。请稍后重试，或重新从 Nexus 文件页获取链接。".to_owned()
        }
        ureq::Error::RedirectFailed => "下载服务器重定向失败，请稍后重试。".to_owned(),
        ureq::Error::Protocol(error) => {
            format!("下载服务器返回了无法解析的响应（{error}），请稍后重试。")
        }
        ureq::Error::Http(error) => {
            format!("Nexus 返回的下载地址或响应格式无效（{error}）。")
        }
        ureq::Error::BadUri(_) => {
            "Nexus 返回的下载地址格式无效。请重新从 Nexus 文件页获取链接。".to_owned()
        }
        ureq::Error::InvalidProxyUrl | ureq::Error::ConnectProxyFailed(_) => {
            "代理连接失败。请检查系统代理或 HTTP_PROXY/HTTPS_PROXY 环境变量后重试。".to_owned()
        }
        _ => "下载连接失败（未知网络错误）。请检查网络、VPN/代理或防火墙后重试。".to_owned(),
    }
}

fn timeout_error(timeout: ureq::Timeout) -> String {
    let reason = match timeout {
        ureq::Timeout::Resolve => "解析下载服务器地址超时",
        ureq::Timeout::Connect => "连接下载服务器超时",
        ureq::Timeout::RecvResponse => "等待下载服务器响应超时",
        ureq::Timeout::RecvBody => "接收下载数据超时",
        _ => "下载网络操作超时",
    };
    format!("{reason}。请检查网络、VPN/代理或防火墙后重试。")
}

fn io_transfer_error(error: &std::io::Error) -> String {
    let reason = match error.kind() {
        std::io::ErrorKind::TimedOut => "连接超时",
        std::io::ErrorKind::ConnectionRefused => "连接被拒绝",
        std::io::ErrorKind::ConnectionReset => "连接被服务器重置",
        std::io::ErrorKind::ConnectionAborted => "连接被中止",
        std::io::ErrorKind::NotConnected => "网络未连接",
        std::io::ErrorKind::NetworkUnreachable => "网络不可达",
        std::io::ErrorKind::HostUnreachable => "无法到达下载服务器",
        std::io::ErrorKind::PermissionDenied => "系统拒绝了网络访问",
        _ => "网络读写失败",
    };
    format!("下载连接失败：{reason}（{error}）。请检查网络、VPN/代理或防火墙后重试。")
}

fn open_downloads_folder() -> Result<(), String> {
    let directory = config::ensure_downloads_dir()?;
    #[cfg(target_os = "windows")]
    let mut command = Command::new("explorer.exe");
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    #[cfg(not(any(unix, target_os = "windows")))]
    return Err("当前系统不支持自动打开文件夹，请手动打开 Downloads 目录。".to_owned());
    #[cfg(any(unix, target_os = "windows"))]
    {
        command
            .arg(&directory)
            .spawn()
            .map_err(|error| format!("无法打开下载文件夹：{error}"))?;
        Ok(())
    }
}

fn paint_background(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    painter.circle_filled(
        pos2(rect.right() - 20.0, rect.top() + 8.0),
        224.0,
        Color32::from_rgba_unmultiplied(108, 92, 238, 10),
    );
    painter.circle_stroke(
        pos2(rect.left() + 36.0, rect.bottom() - 30.0),
        160.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(108, 92, 238, 20)),
    );
    painter.circle_filled(
        pos2(rect.left() + 178.0, rect.bottom() - 92.0),
        5.0,
        Color32::from_rgba_unmultiplied(108, 92, 238, 34),
    );
}

fn status_line(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (dot_rect, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        ui.painter()
            .circle_filled(pos2(dot_rect.left() + 4.0, dot_rect.center().y), 3.0, color);
        ui.add(
            Label::new(RichText::new(text).font(theme::regular(13.0)).color(color))
                .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn missing_key_notice(ui: &mut Ui, action: &mut DownloadAction, compact: bool) {
    Frame::new()
        .fill(Color32::from_rgb(255, 247, 232))
        .stroke(Stroke::new(1.0, Color32::from_rgb(245, 225, 188)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(if compact { 14 } else { 16 }))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    Label::new(
                        RichText::new(
                            "尚未配置 Nexus API Key，NXM 链接暂时无法解析为下载任务。请先到“设置”页配置。",
                        )
                        .font(theme::regular(13.0))
                        .color(theme::WARNING),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
                if small_button(ui, Id::unique(GO_SETTINGS_BUTTON_ID), "前往设置", true) {
                    *action = DownloadAction::GoSettings;
                }
            });
        });
}

fn protocol_card(
    ui: &mut Ui,
    handler: &nxm::NxmHandlerInfo,
    compact: bool,
    action: &mut DownloadAction,
) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                icon_rect,
                CornerRadius::same(12),
                Color32::from_rgb(240, 238, 255),
            );
            icons::paint_nav_icon(
                painter,
                NavIcon::Download,
                icon_rect.center(),
                theme::ACCENT,
                false,
            );
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.label(
                    RichText::new("Nexus 一键下载")
                        .font(theme::bold(18.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.add(
                    Label::new(
                        RichText::new("通过 nxm:// 链接把 Nexus 文件页的下载交给 LMM。")
                            .font(theme::regular(13.0))
                            .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (label, foreground, background, dot) = if handler.is_lmm {
                    (
                        "已接管",
                        theme::SUCCESS,
                        Color32::from_rgb(232, 247, 241),
                        Color32::from_rgb(34, 166, 123),
                    )
                } else if handler.current_command.is_some() {
                    (
                        "未接管",
                        theme::WARNING,
                        Color32::from_rgb(255, 243, 224),
                        Color32::from_rgb(221, 152, 58),
                    )
                } else {
                    (
                        "未设置",
                        theme::TEXT_SECONDARY,
                        Color32::from_rgb(238, 241, 247),
                        theme::TEXT_MUTED,
                    )
                };
                pill_badge(ui, label, foreground, background, dot);
            });
        });

        ui.add_space(12.0);
        ui.add(
            Label::new(
                RichText::new(
                    "1. 在“游览”页点击“下载”打开 Nexus 文件页。\n2. 点击“Mod manager download”（免费账户按页面提示继续）。\n3. 浏览器把 nxm:// 链接交给 LMM 后，文件会自动保存到 文档\\LMManager\\Downloads。",
                )
                .font(theme::regular(13.0))
                .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
        ui.add_space(10.0);
        Frame::new()
            .fill(theme::FIELD_BG)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("当前 nxm:// 处理程序")
                        .font(theme::regular(11.5))
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(3.0);
                if handler.is_lmm {
                    ui.label(
                        RichText::new("LMM（已接管）")
                            .font(theme::bold(13.0))
                            .color(theme::SUCCESS),
                    );
                    if let Some(previous) = handler.previous_executable.as_deref() {
                        ui.add_space(2.0);
                        ui.add(
                            Label::new(
                                RichText::new(format!("之前的处理程序：{previous}"))
                                    .font(theme::regular(12.0))
                                    .color(theme::TEXT_SECONDARY),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    }
                } else if let Some(current) = handler
                    .current_executable
                    .as_deref()
                    .or(handler.current_command.as_deref())
                {
                    ui.add(
                        Label::new(
                            RichText::new(current)
                                .font(theme::regular(12.5))
                                .color(theme::TEXT_PRIMARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                    ui.add_space(3.0);
                    ui.add(
                        Label::new(
                            RichText::new("当前链接由上面的程序接收，LMM 暂时收不到。")
                                .font(theme::regular(12.0))
                                .color(theme::TEXT_SECONDARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                } else {
                    ui.label(
                        RichText::new("尚未注册 nxm:// 处理程序")
                            .font(theme::regular(12.5))
                            .color(theme::TEXT_PRIMARY),
                    );
                }
            });

        ui.add_space(10.0);
        if handler.is_lmm {
            if handler.previous_command.is_some() {
                ui.horizontal_wrapped(|ui| {
                    if action_button(
                        ui,
                        Id::unique(RESTORE_PROTOCOL_BUTTON_ID),
                        "恢复之前的处理程序",
                        ButtonKind::Secondary,
                        true,
                    ) {
                        *action = DownloadAction::RestoreProtocol;
                    }
                });
            }
        } else if cfg!(windows) {
            ui.horizontal_wrapped(|ui| {
                let label = if handler.current_command.is_some() {
                    "改用 LMM 接收"
                } else {
                    "启用 LMM 一键下载"
                };
                if action_button(
                    ui,
                    Id::unique(REGISTER_PROTOCOL_BUTTON_ID),
                    label,
                    ButtonKind::Primary,
                    true,
                ) {
                    *action = DownloadAction::RegisterProtocol;
                }
            });
            ui.add_space(3.0);
            ui.add(
                Label::new(
                    RichText::new("会替换上面的 nxm:// 处理程序并保存恢复记录。")
                        .font(theme::regular(12.0))
                        .color(theme::TEXT_MUTED),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        } else {
            ui.add(
                Label::new(
                    RichText::new("NXM 一键接收目前仅支持 Windows。")
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        }
    });
}

fn tasks_header(ui: &mut Ui, count: usize, action: &mut DownloadAction) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("下载任务")
                .font(theme::bold(18.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(format!("共 {count} 个"))
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if small_button(
                ui,
                Id::unique(OPEN_FOLDER_BUTTON_ID),
                "打开下载文件夹",
                true,
            ) {
                *action = DownloadAction::OpenFolder;
            }
        });
    });
}

fn empty_card(ui: &mut Ui, compact: bool) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                icon_rect,
                CornerRadius::same(14),
                Color32::from_rgb(240, 238, 255),
            );
            icons::paint_nav_icon(
                painter,
                NavIcon::Download,
                icon_rect.center(),
                theme::ACCENT,
                false,
            );
            ui.add_space(12.0);
            ui.label(
                RichText::new("还没有下载任务")
                    .font(theme::bold(18.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "先在“游览”页点击模组的“下载”，再在 Nexus 文件页点击“Mod manager download”。",
                    )
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        });
        ui.add_space(10.0);
    });
}

fn task_card(ui: &mut Ui, task: &DownloadTask, compact: bool, action: &mut DownloadAction) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.add(
                    Label::new(
                        RichText::new(&task.title)
                            .font(theme::bold(17.0))
                            .color(theme::TEXT_PRIMARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(2.0);
                ui.add(
                    Label::new(
                        RichText::new(&task.file_name)
                            .font(theme::regular(12.5))
                            .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (label, foreground, background, dot) = task.status.badge_style();
                pill_badge(ui, label, foreground, background, dot);
            });
        });
        ui.add_space(12.0);

        match task.status {
            DownloadStatus::Queued => {
                ui.add(
                    Label::new(
                        RichText::new("等待前面的下载完成…")
                            .font(theme::regular(13.0))
                            .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            }
            DownloadStatus::Resolving => {
                ui.add(
                    Label::new(
                        RichText::new("正在向 Nexus 获取文件信息和下载地址…")
                            .font(theme::regular(13.0))
                            .color(theme::ACCENT),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            }
            DownloadStatus::Downloading | DownloadStatus::Cancelling => {
                if let Some(total) = task.total_bytes.filter(|total| *total > 0) {
                    let fraction = (task.received as f32 / total as f32).clamp(0.0, 1.0);
                    progress_bar(ui, fraction, theme::ACCENT);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            Label::new(
                                RichText::new(format!(
                                    "已下载 {} / {}",
                                    format_bytes(task.received),
                                    format_bytes(total)
                                ))
                                .font(theme::regular(12.5))
                                .color(theme::TEXT_SECONDARY),
                            )
                            .wrap_mode(TextWrapMode::Truncate),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{:.0}%", fraction * 100.0))
                                    .font(theme::bold(12.5))
                                    .color(theme::ACCENT),
                            );
                        });
                    });
                } else {
                    ui.add(
                        Label::new(
                            RichText::new(format!("已下载 {}", format_bytes(task.received)))
                                .font(theme::regular(13.0))
                                .color(theme::ACCENT),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                }
            }
            DownloadStatus::Completed => {
                if task.total_bytes.is_some_and(|total| total > 0) {
                    progress_bar(ui, 1.0, theme::SUCCESS);
                    ui.add_space(6.0);
                }
                let saved = task
                    .final_path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| task.file_name.clone());
                ui.add(
                    Label::new(
                        RichText::new(format!("已保存到 文档\\LMManager\\Downloads\\{saved}"))
                            .font(theme::regular(12.5))
                            .color(theme::SUCCESS),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            }
            DownloadStatus::Failed => {
                ui.add(
                    Label::new(
                        RichText::new(task.error.as_deref().unwrap_or("下载失败，请重试。"))
                            .font(theme::regular(13.0))
                            .color(theme::DANGER),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            }
            DownloadStatus::Cancelled => {
                ui.add(
                    Label::new(
                        RichText::new("下载已取消，临时文件已删除。")
                            .font(theme::regular(13.0))
                            .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            }
        }

        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if matches!(
                task.status,
                DownloadStatus::Queued | DownloadStatus::Resolving | DownloadStatus::Downloading
            ) && small_button(
                ui,
                Id::unique(("download_task_cancel", task.id)),
                "取消下载",
                true,
            ) {
                *action = DownloadAction::Cancel(task.id);
            }
            if matches!(
                task.status,
                DownloadStatus::Failed | DownloadStatus::Cancelled
            ) {
                if small_button(
                    ui,
                    Id::unique(("download_task_retry", task.id)),
                    "重试",
                    true,
                ) {
                    *action = DownloadAction::Retry(task.id);
                }
                if small_button(
                    ui,
                    Id::unique(("download_task_remove", task.id)),
                    "移除记录",
                    true,
                ) {
                    *action = DownloadAction::Remove(task.id);
                }
            }
            if task.status == DownloadStatus::Completed
                && small_button(
                    ui,
                    Id::unique(("download_task_remove", task.id)),
                    "移除记录",
                    true,
                )
            {
                *action = DownloadAction::Remove(task.id);
            }
        });
    });
}

fn progress_bar(ui: &mut Ui, fraction: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let radius = CornerRadius::same(3);
    ui.painter()
        .rect_filled(rect, radius, Color32::from_rgb(234, 237, 246));
    let width = rect.width() * fraction.clamp(0.0, 1.0);
    if width > 0.5 {
        let filled = Rect::from_min_size(rect.min, vec2(width, rect.height()));
        ui.painter().rect_filled(filled, radius, color);
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::TcpListener,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use eframe::egui::{Event, Pos2, RawInput};

    use super::*;

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "lmm-download-test-{}-{label}-{nonce}-{}",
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

    fn sample_link(expires: u64) -> NxmLink {
        NxmLink {
            mod_id: 1915,
            file_id: 160463,
            key: Some("test-download-key".to_owned()),
            expires: Some(expires),
        }
    }

    fn fake_handler(is_lmm: bool) -> nxm::NxmHandlerInfo {
        nxm::NxmHandlerInfo {
            current_command: Some(
                if is_lmm {
                    r#""C:\Apps\LMM\lmm.exe" "%1""#
                } else {
                    r#""C:\Tools\other-manager.exe" "%1""#
                }
                .to_owned(),
            ),
            current_executable: Some(
                if is_lmm {
                    r"C:\Apps\LMM\lmm.exe"
                } else {
                    r"C:\Tools\other-manager.exe"
                }
                .to_owned(),
            ),
            is_lmm,
            previous_command: None,
            previous_executable: None,
        }
    }

    fn run_download_frame(
        ctx: &egui::Context,
        manager: &mut DownloadManager,
        imports: &mut ModManager,
        key: Option<&str>,
    ) -> Vec<String> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 1200.0))),
            events: Vec::<Event>::new(),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    let _ = manager.show(ui, ui.max_rect(), key, imports);
                });
        });
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn pending_mod_manager(label: &str) -> (TempDir, ModManager) {
        let temp = TempDir::new(label);
        let manager_root = temp.0.join("LMManager");
        let downloads = manager_root.join("Downloads");
        fs::create_dir_all(&downloads).expect("create downloads directory");
        let archive = downloads.join("Downloaded Demo-1.zip");
        let file = File::create(&archive).expect("create pending mod archive");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer
            .start_file("DownloadedDemo/manifest.json", options)
            .expect("write pending manifest");
        write!(
            writer,
            r#"{{"Name":"Downloaded Demo","Author":"Test Author","Version":"1.0.0","UniqueID":"Example.DownloadedDemo"}}"#
        )
        .expect("write manifest data");
        writer
            .start_file("DownloadedDemo/Mod.dll", options)
            .expect("write placeholder DLL");
        writer.write_all(b"fake dll").expect("write DLL data");
        writer.finish().expect("finish pending archive");
        let imports = ModManager::from_root(manager_root);
        (temp, imports)
    }

    fn collect_texts(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_texts(shape, texts);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn file_metadata_and_download_links_are_parsed() {
        let info: NexusFileInfo = serde_json::from_str(
            r#"{
                "name": "Content Patcher 2.9.1",
                "file_name": "Content Patcher 2.9.1-1915-2-9-1-1773542770.zip",
                "size": 381,
                "size_in_bytes": 389967
            }"#,
        )
        .expect("parse file info");
        assert_eq!(info.name, "Content Patcher 2.9.1");
        assert_eq!(info.total_bytes(), Some(389_967));

        let rounded: NexusFileInfo =
            serde_json::from_str(r#"{"size":381}"#).expect("parse rounded size");
        assert_eq!(rounded.total_bytes(), Some(381 * 1024));

        let links: DownloadLinksResponse = serde_json::from_str(
            r#"[{"name":"Nexus CDN","short_name":"Nexus CDN","URI":"https://example.invalid/file.zip"}]"#,
        )
        .expect("parse download links");
        assert_eq!(
            links.into_links()[0].uri,
            "https://example.invalid/file.zip"
        );
        let wrapped: DownloadLinksResponse = serde_json::from_str(
            r#"{"download_links":[{"name":"CDN","short_name":"cdn","URI":"https://example.invalid/wrapped.zip"}]}"#,
        )
        .expect("parse wrapped download links");
        assert_eq!(
            wrapped.into_links()[0].uri,
            "https://example.invalid/wrapped.zip"
        );
    }

    #[test]
    fn download_names_are_sanitized_and_deduplicated() {
        let link = sample_link(9_999_999_999);
        assert_eq!(
            safe_file_name(r"C:\bad\folder\My:Mod?.zip", &link),
            "MyMod.zip"
        );
        assert_eq!(safe_file_name("  .  ", &link), "mod-1915-file-160463.zip");

        let temp = TempDir::new("names");
        fs::write(temp.0.join("mod.zip"), b"old").expect("write existing file");
        assert_eq!(
            unique_download_path(&temp.0, "mod.zip"),
            temp.0.join("mod (2).zip")
        );
        fs::write(temp.0.join("mod (2).zip"), b"older").expect("write second file");
        assert_eq!(
            unique_download_path(&temp.0, "mod.zip"),
            temp.0.join("mod (3).zip")
        );
    }

    #[test]
    fn local_http_download_streams_bytes_and_reports_progress() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind local server");
        let address = listener.local_addr().expect("local address");
        let payload = b"PK\x03\x04 local download payload for LMM".to_vec();
        let server_payload = payload.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept test request");
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            )
            .expect("write test headers");
            stream.write_all(&server_payload).expect("write test body");
        });

        let temp = TempDir::new("transfer");
        let target = temp.0.join("mod.zip");
        let cancel = AtomicBool::new(false);
        let url = format!("http://{address}/mod.zip");
        let mut response = download_agent()
            .get(&url)
            .call()
            .expect("request local test file");
        let mut samples = Vec::new();
        stream_response_to_path(
            &mut response,
            &target,
            None,
            &cancel,
            &mut |received, total| samples.push((received, total)),
        )
        .expect("stream local test file");
        server.join().expect("test server exits");

        assert_eq!(fs::read(&target).expect("read downloaded file"), payload);
        let last = samples.last().expect("at least one progress sample");
        assert_eq!(last.0, payload.len() as u64);
        assert_eq!(last.1, Some(payload.len() as u64));
        assert_eq!(format_bytes(1024), "1.0 KB");
    }

    #[test]
    fn download_manager_accepts_stardew_nxm_links_without_duplicates() {
        let mut manager = DownloadManager::default();
        let raw =
            "nxm://stardewvalley/mods/1915/files/160463?key=abc&expires=9999999999&user_id=42";
        manager.accept_link(raw);
        assert_eq!(manager.tasks.len(), 1);
        assert_eq!(manager.queue.len(), 1);
        assert_eq!(manager.tasks[0].status, DownloadStatus::Queued);
        assert_eq!(manager.tasks[0].title, "模组 #1915");

        manager.accept_link(raw);
        assert_eq!(manager.tasks.len(), 1);
        assert!(manager.notice.as_ref().is_some_and(|notice| {
            notice.0.contains("已经在下载列表中") && notice.1 == theme::WARNING
        }));

        manager.accept_link("nxm://skyrim/mods/1915/files/160463?key=abc&expires=9999999999");
        assert_eq!(manager.tasks.len(), 1);
        assert!(manager.notice.as_ref().is_some_and(|notice| {
            notice.0.contains("只支持星露谷") && notice.1 == theme::DANGER
        }));

        manager.accept_link("nxm://stardewvalley/mods/1915/files/160464?key=abc&expires=1");
        assert_eq!(manager.tasks.len(), 2);
        assert_eq!(manager.tasks[1].status, DownloadStatus::Failed);
        assert!(
            manager.tasks[1]
                .error
                .as_deref()
                .is_some_and(|error| error.contains("已过期"))
        );
    }

    #[test]
    fn download_page_renders_nxm_guidance_and_missing_key_notice() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = DownloadManager {
            handler: Some(fake_handler(false)),
            ..DownloadManager::default()
        };
        let (_temp, mut imports) = pending_mod_manager("download-ui");
        let texts = run_download_frame(&ctx, &mut manager, &mut imports, Some("test-key"));
        for expected in [
            "Nexus 一键下载",
            "Mod manager download",
            "当前 nxm:// 处理程序",
            r"C:\Tools\other-manager.exe",
            "改用 LMM 接收",
            "下载任务",
            "共 0 个",
            "还没有下载任务",
            "待导入的下载",
            "Downloaded Demo-1.zip",
            "导入全部",
        ] {
            assert!(
                texts
                    .iter()
                    .any(|text| text == expected || text.contains(expected)),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(
            ctx.read_response(Id::unique(REGISTER_PROTOCOL_BUTTON_ID))
                .is_some()
        );
        assert!(
            ctx.read_response(Id::unique(OPEN_FOLDER_BUTTON_ID))
                .is_some()
        );
        assert!(
            ctx.read_response(Id::unique(GO_SETTINGS_BUTTON_ID))
                .is_none()
        );
        assert!(
            ctx.read_response(Id::unique(("mods_import", "Downloaded Demo-1.zip")))
                .is_some()
        );

        let mut manager = DownloadManager {
            handler: Some(fake_handler(false)),
            ..DownloadManager::default()
        };
        let texts = run_download_frame(&ctx, &mut manager, &mut imports, None);
        assert!(texts.iter().any(|text| {
            text.contains("尚未配置 Nexus API Key") && text.contains("下载任务")
        }));
        assert!(texts.iter().any(|text| text == "前往设置"));
        assert!(
            ctx.read_response(Id::unique(GO_SETTINGS_BUTTON_ID))
                .is_some()
        );
    }

    #[test]
    fn downloading_task_renders_progress_and_cancel_button() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = DownloadManager {
            handler: Some(fake_handler(false)),
            ..DownloadManager::default()
        };
        manager.tasks.push(DownloadTask {
            id: 7,
            link: sample_link(9_999_999_999),
            title: "Content Patcher 2.9.1".to_owned(),
            file_name: "Content Patcher 2.9.1-1915.zip".to_owned(),
            total_bytes: Some(389_967),
            received: 100_000,
            status: DownloadStatus::Downloading,
            error: None,
            final_path: None,
            cancel: None,
        });
        let (_temp, mut imports) = pending_mod_manager("download-task-ui");
        let texts = run_download_frame(&ctx, &mut manager, &mut imports, Some("test-key"));
        for expected in ["Content Patcher 2.9.1", "下载中", "取消下载", "共 1 个"] {
            assert!(
                texts
                    .iter()
                    .any(|text| text == expected || text.contains(expected)),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(
            ctx.read_response(Id::unique(("download_task_cancel", 7)))
                .is_some()
        );
    }

    #[test]
    fn download_uris_are_percent_encoded_filtered_and_deduplicated() {
        let links = vec![
            DownloadLink {
                uri: "https://supporter-files.nexus-cdn.com/1303/5098/Generic Mod Config Menu 1.16.0.zip?md5=abc&expires=1".to_owned(),
            },
            DownloadLink {
                uri: "https://supporter-files.nexus-cdn.com/1303/5098/Generic%20Mod%20Config%20Menu%201.16.0.zip?md5=abc&expires=1".to_owned(),
            },
            DownloadLink {
                uri: "http://cf-files.nexusmods.com/cdn/insecure.zip".to_owned(),
            },
            DownloadLink {
                uri: "https://cf-files.nexusmods.com/cdn/Static Name.zip".to_owned(),
            },
        ];
        assert_eq!(
            https_download_uris(&links),
            [
                "https://supporter-files.nexus-cdn.com/1303/5098/Generic%20Mod%20Config%20Menu%201.16.0.zip?md5=abc&expires=1",
                "https://cf-files.nexusmods.com/cdn/Static%20Name.zip",
            ]
        );
        assert_eq!(normalize_download_uri("not a url"), None);
    }

    #[test]
    fn download_falls_back_to_the_next_mirror() {
        let temp = TempDir::new("mirror");
        let part = temp.0.join(".download.part");
        let cancel = AtomicBool::new(false);
        let uris = [
            "https://mirror-one.example/mod.zip".to_owned(),
            "https://mirror-two.example/mod.zip".to_owned(),
        ];
        let mut attempts = 0;
        let result = download_from_mirrors(&uris, &part, &cancel, |_uri| {
            attempts += 1;
            if attempts == 1 {
                fs::write(&part, b"partial").expect("write partial attempt");
                Err(JobFailure::Message("无法连接下载服务器。".to_owned()))
            } else {
                assert!(!part.exists(), "failed partial file must be removed");
                fs::write(&part, b"complete").expect("write completed attempt");
                Ok(())
            }
        });
        assert!(result.is_ok());
        assert_eq!(attempts, 2);
        assert_eq!(fs::read(&part).expect("read completed file"), b"complete");
    }

    #[test]
    fn all_mirror_failures_report_hosts_and_reasons() {
        let temp = TempDir::new("mirror-errors");
        let part = temp.0.join(".download.part");
        let cancel = AtomicBool::new(false);
        let uris = [
            "https://mirror-one.example/mod.zip".to_owned(),
            "https://mirror-two.example/mod.zip".to_owned(),
        ];
        let result = download_from_mirrors(&uris, &part, &cancel, |uri| {
            let reason = if uri.contains("one") {
                "无法连接下载服务器。"
            } else {
                "下载服务器暂时不可用（HTTP 503）。"
            };
            Err(JobFailure::Message(reason.to_owned()))
        });
        let Err(JobFailure::Message(message)) = result else {
            panic!("both mirror attempts must fail");
        };
        assert!(message.contains("2 个下载地址均失败"));
        assert!(message.contains("mirror-one.example：无法连接下载服务器。"));
        assert!(message.contains("mirror-two.example：下载服务器暂时不可用（HTTP 503）。"));
    }

    #[test]
    fn transfer_errors_keep_actionable_details() {
        assert!(transfer_error(ureq::Error::HostNotFound).contains("DNS 解析失败"));
        let reset = ureq::Error::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "reset by peer",
        ));
        assert!(transfer_error(reset).contains("连接被服务器重置"));
        assert!(transfer_error(ureq::Error::StatusCode(403)).contains("下载地址已失效"));
    }
}
