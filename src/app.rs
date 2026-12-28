use std::{
    path::{Path, PathBuf},
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Label, Layout, Margin,
    Pos2, Rect, RichText, Sense, Shadow, Stroke, StrokeKind, TextEdit, TextWrapMode, Ui, Vec2,
    pos2, vec2,
};

use crate::icons::{self, NavIcon};
use crate::{
    about::AboutPage,
    backup::BackupManager,
    browse::{BrowseState, NexusKeySettings},
    config,
    downloads::DownloadManager,
    installer::{self, InstallerEvent, InstallerOutcome, InstallerProgress},
    localize::{AiSettings, LocalizationManager},
    mods::{self, ModManager},
    nxm, stardew, theme,
    workshop::WorkshopPage,
};

const PATH_INPUT_ID: &str = "settings_path_input";
const SAVE_BUTTON_ID: &str = "settings_save_button";
const REDETECT_BUTTON_ID: &str = "settings_redetect_button";
const SMAPI_INSTALL_BUTTON_ID: &str = "settings_smapi_install_button";
const MANAGE_GO_SETTINGS_BUTTON_ID: &str = "manage_go_settings_button";
const SETTINGS_OPEN_GAME_FOLDER_BUTTON_ID: &str = "settings_open_game_folder_button";
const HOME_STEAM_BUTTON_ID: &str = "home_launch_steam_button";
const HOME_SMAPI_BUTTON_ID: &str = "home_launch_smapi_button";
const WORKSHOP_ENTRY_BUTTON_ID: &str = "workshop_entry_button";
const WORKSHOP_ENTRY_HEIGHT: f32 = 34.0;

const SIDEBAR_GUTTER: f32 = 24.0;
const BRAND_LOGO_SIZE: f32 = 44.0;
const BRAND_TEXT_GAP: f32 = 15.0;
const BRAND_SUBTITLE: &str = "星露谷mod管理器";
const NAV_START_Y: f32 = 143.0;
const NAV_ITEM_HEIGHT: f32 = 46.0;
const NAV_ITEM_GAP: f32 = 6.0;
const NAV_COMPACT_THRESHOLD: f32 = 680.0;
const NAV_COMPACT_ITEM_HEIGHT: f32 = 40.0;
const NAV_COMPACT_ITEM_GAP: f32 = 4.0;
const NAV_SIDE_MARGIN: f32 = 16.0;

/// 左侧导航的全部页面。其他页面当前有意保持空白。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Manage,
    Localization,
    Tour,
    Download,
    Backup,
    About,
    Settings,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Home,
        Self::Manage,
        Self::Localization,
        Self::Tour,
        Self::Download,
        Self::Backup,
        Self::About,
        Self::Settings,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "首页",
            Self::Manage => "管理",
            Self::Localization => "汉化",
            Self::Tour => "游览",
            Self::Download => "下载",
            Self::About => "关于",
            Self::Backup => "备份",
            Self::Settings => "设置",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Manage => "manage",
            Self::Localization => "localization",
            Self::Tour => "tour",
            Self::Download => "download",
            Self::About => "about",
            Self::Backup => "backup",
            Self::Settings => "settings",
        }
    }

    pub const fn icon(self) -> NavIcon {
        match self {
            Self::Home => NavIcon::Home,
            Self::Manage => NavIcon::Manage,
            Self::Localization => NavIcon::Localize,
            Self::Tour => NavIcon::Tour,
            Self::Download => NavIcon::Download,
            Self::About => NavIcon::About,
            Self::Backup => NavIcon::Backup,
            Self::Settings => NavIcon::Settings,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Home => 0,
            Self::Manage => 1,
            Self::Localization => 2,
            Self::Tour => 3,
            Self::Download => 4,
            Self::Backup => 5,
            Self::About => 6,
            Self::Settings => 7,
        }
    }
}

fn navigation_metrics(sidebar_height: f32) -> (f32, f32) {
    if sidebar_height < NAV_COMPACT_THRESHOLD {
        (NAV_COMPACT_ITEM_HEIGHT, NAV_COMPACT_ITEM_GAP)
    } else {
        (NAV_ITEM_HEIGHT, NAV_ITEM_GAP)
    }
}

fn workshop_entry_rect(sidebar_rect: Rect) -> Rect {
    let footer_line_y = sidebar_rect.bottom() - 62.0;
    Rect::from_min_size(
        pos2(
            sidebar_rect.left() + NAV_SIDE_MARGIN,
            footer_line_y - 10.0 - WORKSHOP_ENTRY_HEIGHT,
        ),
        vec2(
            sidebar_rect.width() - NAV_SIDE_MARGIN * 2.0,
            WORKSHOP_ENTRY_HEIGHT,
        ),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathSource {
    Auto,
    Manual,
    Missing,
}

impl PathSource {
    fn badge_style(self) -> (&'static str, Color32, Color32, Color32) {
        match self {
            Self::Auto => (
                "自动检测",
                Color32::from_rgb(24, 132, 100),
                Color32::from_rgb(232, 247, 241),
                Color32::from_rgb(34, 166, 123),
            ),
            Self::Manual => (
                "手动设置",
                theme::ACCENT_DEEP,
                Color32::from_rgb(239, 236, 255),
                theme::ACCENT,
            ),
            Self::Missing => (
                "未检测到",
                Color32::from_rgb(166, 98, 18),
                Color32::from_rgb(255, 243, 224),
                Color32::from_rgb(221, 152, 58),
            ),
        }
    }

    fn caption(self) -> &'static str {
        match self {
            Self::Auto => "已自动检测，可直接修改并保存。",
            Self::Manual => "当前为手动设置，可修改或重新检测。",
            Self::Missing => "未自动检测到，请手动填写路径。",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SettingsNotice {
    Saved,
    SavedInvalid,
    AutoApplied,
    AutoMissing,
    AutoMissingKeptManual,
    RestoredAuto,
    ClearedMissing,
    SaveFailed(String),
    OpenFailed(String),
}

impl SettingsNotice {
    fn message(&self) -> (String, Color32) {
        match self {
            Self::Saved => (
                "手动路径已保存，已找到星露谷游戏目录。".to_owned(),
                theme::SUCCESS,
            ),
            Self::SavedInvalid => (
                "路径已保存，但未找到星露谷游戏，请检查路径。".to_owned(),
                theme::WARNING,
            ),
            Self::AutoApplied => (
                "已重新检测并应用自动检测到的路径。".to_owned(),
                theme::SUCCESS,
            ),
            Self::AutoMissing => (
                "未检测到星露谷，请手动填写游戏根目录。".to_owned(),
                theme::WARNING,
            ),
            Self::AutoMissingKeptManual => (
                "未检测到新的星露谷路径，已保留当前路径。".to_owned(),
                theme::WARNING,
            ),
            Self::RestoredAuto => ("已恢复使用自动检测到的路径。".to_owned(), theme::SUCCESS),
            Self::ClearedMissing => (
                "已清除手动路径，但未检测到星露谷，请手动填写。".to_owned(),
                theme::WARNING,
            ),
            Self::SaveFailed(error) => (format!("保存失败：{error}"), theme::DANGER),
            Self::OpenFailed(error) => (format!("无法打开文件夹：{error}"), theme::DANGER),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsAction {
    None,
    Save,
    Redetect,
    OpenFolder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallerPurpose {
    Install,
    Uninstall,
}

impl InstallerPurpose {
    fn completion_message(self, version: &str) -> String {
        let program = if version.is_empty() || version == "未知" {
            "SMAPI 安装程序".to_owned()
        } else {
            format!("SMAPI {version} 安装程序")
        };
        match self {
            Self::Install => format!("已启动 {program}，请在窗口中选择安装选项。"),
            Self::Uninstall => format!("已启动 {program}，请在窗口中选择卸载选项。"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmapiAction {
    None,
    Install,
    Uninstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HomeLaunchAction {
    None,
    Steam,
    Smapi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SmapiFeedback {
    text: String,
    color: Color32,
}

struct InstallerTask {
    purpose: InstallerPurpose,
    receiver: std::sync::mpsc::Receiver<InstallerEvent>,
    progress: Option<InstallerProgress>,
}

impl InstallerTask {
    fn caption(&self) -> String {
        match &self.progress {
            None => "正在准备 SMAPI 安装程序…".to_owned(),
            Some(InstallerProgress::Resolving) => "正在获取 SMAPI 最新版本…".to_owned(),
            Some(InstallerProgress::Downloading {
                version,
                received,
                total,
            }) => {
                let megabytes = *received as f64 / (1024.0 * 1024.0);
                match total {
                    Some(total) if *total > 0 => {
                        let percent = ((*received as f64 / *total as f64) * 100.0)
                            .clamp(0.0, 100.0)
                            .round();
                        format!("正在下载 SMAPI {version}（{percent:.0}%，{megabytes:.1} MB）…")
                    }
                    _ => format!("正在下载 SMAPI {version}（{megabytes:.1} MB）…"),
                }
            }
            Some(InstallerProgress::Extracting { .. }) => "正在解压 SMAPI 安装包…".to_owned(),
            Some(InstallerProgress::Launching { .. }) => "正在启动 SMAPI 安装程序…".to_owned(),
        }
    }

    fn fraction(&self) -> f32 {
        match &self.progress {
            Some(InstallerProgress::Downloading {
                received,
                total: Some(total),
                ..
            }) if *total > 0 => (*received as f32 / *total as f32).clamp(0.0, 1.0),
            Some(InstallerProgress::Extracting { .. } | InstallerProgress::Launching { .. }) => 1.0,
            _ => 0.04,
        }
    }
}

pub struct LmmApp {
    current: Page,
    path_input: String,
    applied_path: Option<String>,
    auto_detected: Option<String>,
    path_source: PathSource,
    notice: Option<SettingsNotice>,
    config_file: Option<PathBuf>,
    smapi: Option<stardew::SmapiInstallation>,
    installer: Option<InstallerTask>,
    smapi_feedback: Option<SmapiFeedback>,
    home_feedback: Option<SmapiFeedback>,
    smapi_watch_from: Option<bool>,
    next_smapi_scan: Option<Instant>,
    browse: BrowseState,
    nexus_key: NexusKeySettings,
    ai_settings: AiSettings,
    localization: LocalizationManager,
    workshop: WorkshopPage,
    workshop_open: bool,
    about: AboutPage,
    backup: BackupManager,
    downloads: DownloadManager,
    mods: ModManager,
}

impl Default for LmmApp {
    fn default() -> Self {
        Self::from_paths(None, None, None)
    }
}

impl LmmApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::configure(&cc.egui_ctx);
        installer::initialize_manager_directory();
        config::migrate_legacy_files();
        let config_file = stardew::config_file_path();
        let manual_path = config_file
            .as_deref()
            .and_then(stardew::read_manual_path_from);
        let auto_detected =
            stardew::detect_stardew_path().map(|path| path.to_string_lossy().into_owned());
        let mut app = Self::from_paths(config_file, auto_detected, manual_path);
        app.nexus_key = NexusKeySettings::load_from_disk();
        app.ai_settings = AiSettings::load_from_disk();
        nxm::set_repaint_handler({
            let ctx = cc.egui_ctx.clone();
            move || ctx.request_repaint()
        });
        if nxm::has_pending_links() {
            app.current = Page::Download;
        }
        app
    }

    fn from_paths(
        config_file: Option<PathBuf>,
        auto_detected: Option<String>,
        manual_path: Option<String>,
    ) -> Self {
        let manual_path = manual_path.filter(|path| !path.trim().is_empty());
        let (applied_path, path_source, path_input) = match manual_path {
            Some(path) => (Some(path.clone()), PathSource::Manual, path),
            None => match auto_detected.clone() {
                Some(path) => (Some(path.clone()), PathSource::Auto, path),
                None => (None, PathSource::Missing, String::new()),
            },
        };
        let mut app = Self {
            current: Page::Home,
            path_input,
            applied_path,
            auto_detected,
            path_source,
            notice: None,
            config_file,
            smapi: None,
            installer: None,
            smapi_feedback: None,
            home_feedback: None,
            smapi_watch_from: None,
            next_smapi_scan: None,
            browse: BrowseState::default(),
            nexus_key: NexusKeySettings::default(),
            ai_settings: AiSettings::default(),
            localization: LocalizationManager::default(),
            workshop: WorkshopPage::default(),
            workshop_open: false,
            about: AboutPage::default(),
            backup: BackupManager::default(),
            downloads: DownloadManager::default(),
            mods: ModManager::default(),
        };
        app.refresh_smapi();
        app
    }

    #[cfg(test)]
    pub fn current_page(&self) -> Page {
        self.current
    }

    /// 将页面切换到相邻项，并首尾循环。
    pub fn step_page(&mut self, delta: isize) {
        let count = Page::ALL.len() as isize;
        let next = (self.current.index() as isize + delta).rem_euclid(count) as usize;
        self.current = Page::ALL[next];
    }

    fn select(&mut self, page: Page) {
        self.current = page;
    }

    fn is_path_dirty(&self) -> bool {
        self.path_input.trim() != self.applied_path.as_deref().unwrap_or("")
    }

    /// 根据当前生效的游戏路径刷新 SMAPI 安装状态与版本信息。
    fn refresh_smapi(&mut self) {
        self.smapi = self
            .applied_path
            .as_deref()
            .map(Path::new)
            .filter(|game_dir| stardew::looks_like_game_dir(game_dir))
            .map(stardew::inspect_smapi);
    }

    fn clear_smapi_activity(&mut self) {
        self.smapi_feedback = None;
        self.home_feedback = None;
        self.smapi_watch_from = None;
        self.next_smapi_scan = None;
    }

    fn begin_installer(
        &mut self,
        purpose: InstallerPurpose,
        receiver: std::sync::mpsc::Receiver<InstallerEvent>,
    ) {
        if self.installer.is_some() || self.smapi.is_none() {
            return;
        }
        self.installer = Some(InstallerTask {
            purpose,
            receiver,
            progress: None,
        });
        self.smapi_feedback = None;
        self.home_feedback = None;
        self.smapi_watch_from = None;
        self.next_smapi_scan = None;
    }

    fn start_smapi_installer(&mut self, purpose: InstallerPurpose) {
        if self.installer.is_some() || self.smapi.is_none() {
            return;
        }
        let receiver = installer::spawn_smapi_installer();
        self.begin_installer(purpose, receiver);
    }

    fn poll_installer(&mut self, ctx: &egui::Context) {
        let Some(task) = self.installer.as_mut() else {
            return;
        };
        let mut finished = None;
        loop {
            match task.receiver.try_recv() {
                Ok(InstallerEvent::Progress(progress)) => task.progress = Some(progress),
                Ok(InstallerEvent::Finished(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Err("SMAPI 安装任务意外中断。".to_owned()));
                    break;
                }
            }
        }

        let Some(result) = finished else {
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        };
        let Some(task) = self.installer.take() else {
            return;
        };
        match result {
            Ok(InstallerOutcome { version, .. }) => {
                let installed_before = self.smapi.as_ref().is_some_and(|info| info.installed);
                self.smapi_watch_from = Some(installed_before);
                self.next_smapi_scan = Some(Instant::now() + Duration::from_millis(700));
                self.smapi_feedback = Some(SmapiFeedback {
                    text: task.purpose.completion_message(&version),
                    color: theme::SUCCESS,
                });
                ctx.request_repaint_after(Duration::from_millis(800));
            }
            Err(error) => {
                self.smapi_feedback = Some(SmapiFeedback {
                    text: format!("无法打开 SMAPI 安装程序：{error}"),
                    color: theme::DANGER,
                });
            }
        }
    }

    fn poll_smapi_change(&mut self, ctx: &egui::Context) {
        if self.smapi_watch_from.is_none() || self.current != Page::Settings {
            return;
        }
        let now = Instant::now();
        if self.next_smapi_scan.is_some_and(|next| now >= next) {
            self.refresh_smapi();
            let installed = self.smapi.as_ref().is_some_and(|info| info.installed);
            if Some(installed) == self.smapi_watch_from {
                self.next_smapi_scan = Some(now + Duration::from_millis(800));
            } else {
                self.smapi_watch_from = None;
                self.next_smapi_scan = None;
                self.smapi_feedback = None;
                self.home_feedback = None;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(800));
    }

    fn status_message(&self) -> (String, Color32) {
        if let Some(notice) = &self.notice {
            return notice.message();
        }

        let cleaned = stardew::clean_user_path(&self.path_input);
        if cleaned.is_empty() {
            let message = if self.auto_detected.is_some() {
                "留空并保存将恢复使用自动检测到的路径。"
            } else {
                "请输入星露谷游戏根目录，或点击“重新检测”。"
            };
            return (message.to_owned(), theme::TEXT_SECONDARY);
        }

        let valid = stardew::looks_like_game_dir(Path::new(&cleaned));
        let dirty = self.is_path_dirty();
        match (valid, dirty) {
            (true, true) => (
                "路径有效，已找到星露谷游戏目录。修改尚未保存。".to_owned(),
                theme::ACCENT,
            ),
            (true, false) => ("已找到星露谷游戏目录。".to_owned(), theme::SUCCESS),
            (false, true) => (
                "未在该路径下找到星露谷游戏，请检查后再保存。".to_owned(),
                theme::WARNING,
            ),
            (false, false) => (
                "当前路径下未找到星露谷游戏，请检查或重新检测。".to_owned(),
                theme::WARNING,
            ),
        }
    }

    /// 保存手动路径；留空保存时删除手动设置并恢复自动检测结果。
    fn save_path(&mut self) {
        if !self.is_path_dirty() {
            return;
        }

        let cleaned = stardew::clean_user_path(&self.path_input);
        if cleaned.is_empty() {
            let Some(config_file) = &self.config_file else {
                self.notice = Some(SettingsNotice::SaveFailed(
                    "无法定位当前用户的配置目录。".to_owned(),
                ));
                return;
            };
            if let Err(error) = stardew::write_manual_path_to(config_file, None) {
                self.notice = Some(SettingsNotice::SaveFailed(error.to_string()));
                return;
            }

            match self.auto_detected.clone() {
                Some(auto_path) => {
                    self.path_input = auto_path.clone();
                    self.applied_path = Some(auto_path);
                    self.path_source = PathSource::Auto;
                    self.notice = Some(SettingsNotice::RestoredAuto);
                    self.refresh_smapi();
                    self.clear_smapi_activity();
                }
                None => {
                    self.path_input.clear();
                    self.applied_path = None;
                    self.path_source = PathSource::Missing;
                    self.notice = Some(SettingsNotice::ClearedMissing);
                    self.refresh_smapi();
                    self.clear_smapi_activity();
                }
            }
            return;
        }

        let save_result = match &self.config_file {
            Some(config_file) => stardew::write_manual_path_to(config_file, Some(cleaned.as_str())),
            None => Err(std::io::Error::other("无法定位当前用户的配置目录")),
        };
        match save_result {
            Ok(()) => {
                let valid = stardew::looks_like_game_dir(Path::new(&cleaned));
                self.path_input = cleaned.clone();
                self.applied_path = Some(cleaned);
                self.path_source = PathSource::Manual;
                self.refresh_smapi();
                self.clear_smapi_activity();
                self.notice = Some(if valid {
                    SettingsNotice::Saved
                } else {
                    SettingsNotice::SavedInvalid
                });
            }
            Err(error) => {
                self.notice = Some(SettingsNotice::SaveFailed(error.to_string()));
            }
        }
    }

    fn redetect_path(&mut self) {
        let detected =
            stardew::detect_stardew_path().map(|path| path.to_string_lossy().into_owned());
        self.apply_detection_result(detected);
    }

    /// 应用一次检测结果。检测成功会覆盖并清除手动设置；检测失败则保留手动路径。
    fn apply_detection_result(&mut self, detected: Option<String>) {
        self.auto_detected = detected.clone();
        if let Some(auto_path) = detected {
            let clear_result = match &self.config_file {
                Some(config_file) => stardew::write_manual_path_to(config_file, None),
                None => Ok(()),
            };
            self.path_input = auto_path.clone();
            self.applied_path = Some(auto_path);
            self.path_source = PathSource::Auto;
            self.refresh_smapi();
            self.clear_smapi_activity();
            self.notice = Some(match clear_result {
                Ok(()) => SettingsNotice::AutoApplied,
                Err(error) => SettingsNotice::SaveFailed(format!(
                    "已应用自动检测结果，但无法清除手动设置：{error}"
                )),
            });
        } else if self.path_source == PathSource::Manual {
            self.notice = Some(SettingsNotice::AutoMissingKeptManual);
        } else {
            self.path_input.clear();
            self.applied_path = None;
            self.path_source = PathSource::Missing;
            self.notice = Some(SettingsNotice::AutoMissing);
            self.refresh_smapi();
            self.clear_smapi_activity();
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();

        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(theme::SIDEBAR_WIDTH, rect.height())),
            CornerRadius::ZERO,
            theme::SIDEBAR_BG,
        );

        // 侧栏底部的低对比度圆形装饰，给深色背景增加一点层次。
        painter.circle_filled(
            pos2(rect.left() - 34.0, rect.bottom() - 6.0),
            182.0,
            Color32::from_rgba_unmultiplied(103, 88, 235, 16),
        );
        painter.circle_stroke(
            pos2(rect.right() + 18.0, rect.top() + rect.height() * 0.42),
            112.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 8)),
        );
        painter.line_segment(
            [
                pos2(rect.right() - 0.5, rect.top()),
                pos2(rect.right() - 0.5, rect.bottom()),
            ],
            Stroke::new(1.0, theme::SIDEBAR_BORDER),
        );

        self.brand(&painter, rect);
        self.navigation(ui, &painter, rect);
        self.workshop_entry(ui, &painter, rect);
        self.footer(&painter, rect);
    }

    fn workshop_entry(&mut self, ui: &mut Ui, painter: &egui::Painter, rect: Rect) {
        let entry_rect = workshop_entry_rect(rect);
        let response = ui
            .interact(
                entry_rect,
                Id::unique(WORKSHOP_ENTRY_BUTTON_ID),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let hover =
            ui.ctx()
                .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.10);
        painter.add(
            Shadow {
                offset: [0, 6],
                blur: 16,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(61, 46, 196, (72.0 * hover.max(0.4)) as u8),
            }
            .as_shape(entry_rect, CornerRadius::same(10)),
        );
        icons::gradient_round_rect(
            painter,
            entry_rect,
            10.0,
            Color32::from_rgb(137, 122, 252),
            Color32::from_rgb(91, 76, 226),
        );
        if hover > 0.0 {
            painter.rect_filled(
                entry_rect,
                CornerRadius::same(10),
                Color32::from_rgba_unmultiplied(255, 255, 255, (18.0 * hover).round() as u8),
            );
        }
        painter.rect_stroke(
            entry_rect,
            CornerRadius::same(10),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 40)),
            StrokeKind::Inside,
        );
        icons::paint_sparkle(
            painter,
            pos2(entry_rect.left() + 22.0, entry_rect.center().y),
            7.8,
            Color32::WHITE,
        );
        painter.text(
            pos2(entry_rect.left() + 40.0, entry_rect.center().y),
            Align2::LEFT_CENTER,
            "制作工坊",
            theme::bold(13.5),
            Color32::WHITE,
        );
        if response
            .on_hover_text("无需写代码，生成 Content Patcher 内容替换模组")
            .clicked()
        {
            self.workshop_open = true;
            ui.ctx().request_repaint();
        }
    }

    fn brand(&self, painter: &egui::Painter, rect: Rect) {
        let logo = Rect::from_min_size(
            pos2(rect.left() + SIDEBAR_GUTTER, rect.top() + 28.0),
            Vec2::splat(BRAND_LOGO_SIZE),
        );

        painter.add(
            Shadow {
                offset: [0, 8],
                blur: 22,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(4, 7, 19, 110),
            }
            .as_shape(logo, CornerRadius::same(13)),
        );
        icons::gradient_round_rect(
            painter,
            logo,
            13.0,
            Color32::from_rgb(137, 122, 252),
            Color32::from_rgb(91, 76, 226),
        );
        painter.rect_stroke(
            logo,
            CornerRadius::same(13),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
            StrokeKind::Inside,
        );
        icons::paint_sparkle(
            painter,
            logo.center() + vec2(-1.5, 0.0),
            11.5,
            Color32::WHITE,
        );
        painter.circle_filled(logo.center() + vec2(11.5, -11.5), 2.2, theme::MINT);

        painter.text(
            pos2(logo.right() + BRAND_TEXT_GAP, rect.top() + 39.0),
            Align2::LEFT_CENTER,
            "LMM",
            theme::bold(25.0),
            Color32::from_rgb(246, 248, 253),
        );
        painter.text(
            pos2(logo.right() + BRAND_TEXT_GAP, rect.top() + 64.0),
            Align2::LEFT_CENTER,
            BRAND_SUBTITLE,
            theme::regular(11.5),
            theme::SIDEBAR_MUTED,
        );
    }

    fn navigation(&mut self, ui: &mut Ui, painter: &egui::Painter, rect: Rect) {
        painter.text(
            pos2(rect.left() + SIDEBAR_GUTTER, rect.top() + 123.0),
            Align2::LEFT_CENTER,
            "导航",
            theme::regular(11.5),
            Color32::from_rgb(111, 124, 153),
        );

        let (item_height, item_gap) = navigation_metrics(rect.height());
        let item_size = vec2(rect.width() - NAV_SIDE_MARGIN * 2.0, item_height);
        let mut y = rect.top() + NAV_START_Y;

        for page in Page::ALL {
            let item_rect = Rect::from_min_size(pos2(rect.left() + NAV_SIDE_MARGIN, y), item_size);
            let response = ui
                .interact(
                    item_rect,
                    ui.make_persistent_id(("nav", page.id())),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let selected = self.current == page;
            let keyboard_activate = response.has_focus()
                && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space));
            if response.clicked() || keyboard_activate {
                self.select(page);
            }

            let hover_t = ui.ctx().animate_bool_with_time(
                response.id.with("hover_t"),
                response.hovered() && !selected,
                0.10,
            );

            if selected {
                painter.add(
                    Shadow {
                        offset: [0, 7],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(61, 46, 196, 92),
                    }
                    .as_shape(item_rect, CornerRadius::same(12)),
                );
                icons::gradient_round_rect(
                    painter,
                    item_rect,
                    12.0,
                    theme::ACCENT_LIGHT,
                    theme::ACCENT_DEEP,
                );
                painter.rect_stroke(
                    item_rect,
                    CornerRadius::same(12),
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
                    StrokeKind::Inside,
                );
                // 选中项外侧的短竖条，和胶囊按钮保持一点呼吸空间。
                painter.rect_filled(
                    Rect::from_center_size(
                        pos2(rect.left() + 8.0, item_rect.center().y),
                        vec2(4.0, 20.0),
                    ),
                    CornerRadius::same(2),
                    theme::ACCENT_LIGHT,
                );
            } else if hover_t > 0.0 {
                painter.rect_filled(
                    item_rect,
                    CornerRadius::same(12),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (13.0 * hover_t).round() as u8),
                );
            }

            if response.has_focus() {
                painter.rect_stroke(
                    item_rect,
                    CornerRadius::same(12),
                    Stroke::new(1.5, theme::ACCENT_LIGHT),
                    StrokeKind::Outside,
                );
            }

            let icon_color = if selected {
                Color32::WHITE
            } else {
                theme::mix(
                    theme::SIDEBAR_ICON,
                    Color32::from_rgb(205, 214, 232),
                    hover_t,
                )
            };
            let text_color = if selected {
                Color32::WHITE
            } else {
                theme::mix(
                    theme::SIDEBAR_TEXT,
                    Color32::from_rgb(238, 242, 250),
                    hover_t,
                )
            };

            icons::paint_nav_icon(
                painter,
                page.icon(),
                pos2(item_rect.left() + 31.0, item_rect.center().y),
                icon_color,
                selected,
            );
            let label_font = if selected {
                theme::bold(15.0)
            } else {
                theme::regular(15.0)
            };
            painter.text(
                pos2(item_rect.left() + 58.0, item_rect.center().y),
                Align2::LEFT_CENTER,
                page.label(),
                label_font,
                text_color,
            );

            y += item_height + item_gap;
        }
    }

    fn footer(&self, painter: &egui::Painter, rect: Rect) {
        let line_y = rect.bottom() - 62.0;
        painter.line_segment(
            [
                pos2(rect.left() + 24.0, line_y),
                pos2(rect.right() - 24.0, line_y),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 12)),
        );
        let baseline = rect.bottom() - 34.0;
        painter.circle_filled(
            pos2(rect.left() + 30.0, baseline),
            3.0,
            Color32::from_rgb(98, 211, 171),
        );
        painter.text(
            pos2(rect.left() + 41.0, baseline),
            Align2::LEFT_CENTER,
            "LMM · v0.1.0",
            theme::regular(12.0),
            theme::SIDEBAR_MUTED,
        );
    }

    /// 管理页：基础配置齐全后管理模组库与游戏目录部署。
    fn manage(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let has_game = self
            .applied_path
            .as_deref()
            .map(Path::new)
            .is_some_and(stardew::looks_like_game_dir);
        let has_smapi = self.smapi.as_ref().is_some_and(|info| info.installed);
        if has_game && has_smapi {
            if let Some(game_dir) = self.applied_path.as_deref() {
                let key = self.nexus_key.saved_key().map(str::to_owned);
                self.mods
                    .show(ui, rect, Path::new(game_dir), key.as_deref());
            }
            return false;
        }

        let painter = ui.painter().clone();
        painter.circle_filled(
            pos2(rect.right() - 18.0, rect.top() + 8.0),
            220.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 10),
        );
        painter.circle_stroke(
            pos2(rect.left() + 34.0, rect.bottom() - 28.0),
            158.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(108, 92, 238, 20)),
        );
        painter.circle_filled(
            pos2(rect.left() + 176.0, rect.bottom() - 90.0),
            5.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 34),
        );

        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 24.0 } else { 40.0 };
        let top_padding = if compact { 24.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0)
            .clamp(360.0, 640.0)
            .min(rect.width() - 24.0);
        let container = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top() + top_padding),
            vec2(width, rect.height() - top_padding - 18.0),
        );
        let description = match (has_game, has_smapi) {
            (false, false) => {
                "还没有配置星露谷游戏目录，也没有安装 SMAPI。请先前往“设置”页完成基础配置。"
            }
            (false, true) => "尚未配置有效的星露谷游戏目录。请先前往“设置”页配置游戏路径。",
            (true, false) => "已找到游戏目录，但尚未安装 SMAPI。请先前往“设置”页安装 SMAPI。",
            (true, true) => "",
        };
        let mut go_settings = false;

        let _ = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(container)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(width);
                ui.label(
                    RichText::new("管理")
                        .font(theme::bold(30.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("管理星露谷的游戏与模组。")
                        .font(theme::regular(14.0))
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(if compact { 16.0 } else { 22.0 });

                Frame::new()
                    .fill(theme::CARD_BG)
                    .stroke(Stroke::new(1.0, theme::CARD_BORDER))
                    .corner_radius(CornerRadius::same(24))
                    .inner_margin(Margin::same(if compact { 22 } else { 28 }))
                    .shadow(Shadow {
                        offset: [0, 18],
                        blur: 44,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(50, 58, 104, 22),
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                            let painter = ui.painter();
                            painter.rect_filled(
                                icon_rect,
                                CornerRadius::same(14),
                                Color32::from_rgb(240, 238, 255),
                            );
                            icons::paint_sparkle(painter, icon_rect.center(), 12.0, theme::ACCENT);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.add_space(1.0);
                                ui.label(
                                    RichText::new("请先完成基础配置")
                                        .font(theme::bold(20.0))
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.add_space(3.0);
                                ui.add(
                                    Label::new(
                                        RichText::new(description)
                                            .font(theme::regular(13.0))
                                            .color(theme::TEXT_SECONDARY),
                                    )
                                    .wrap_mode(TextWrapMode::Wrap),
                                );
                            });
                        });

                        ui.add_space(18.0);
                        config_check_row(
                            ui,
                            "星露谷游戏目录",
                            has_game,
                            if has_game { "已配置" } else { "未配置" },
                        );
                        ui.add_space(8.0);
                        config_check_row(
                            ui,
                            "SMAPI",
                            has_smapi,
                            if has_smapi { "已安装" } else { "未安装" },
                        );
                        ui.add_space(18.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 42.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if action_button(
                                    ui,
                                    Id::unique(MANAGE_GO_SETTINGS_BUTTON_ID),
                                    "前往设置",
                                    ButtonKind::Primary,
                                    true,
                                ) {
                                    go_settings = true;
                                }
                            },
                        );
                    });
            },
        );
        go_settings
    }

    fn home(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        let center = rect.center();

        // 内容区背景装饰：大面积极浅的圆与细线圆环。
        painter.circle_filled(
            pos2(rect.right() - 26.0, rect.top() + 4.0),
            244.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 11),
        );
        painter.circle_stroke(
            pos2(rect.right() - 76.0, rect.top() + 66.0),
            118.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(108, 92, 238, 24)),
        );
        painter.circle_filled(
            pos2(rect.right() - 236.0, rect.top() + 112.0),
            5.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 42),
        );
        painter.circle_stroke(
            pos2(rect.left() + 18.0, rect.bottom() - 22.0),
            158.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(108, 92, 238, 22)),
        );
        painter.circle_filled(
            pos2(rect.left() + 164.0, rect.bottom() - 96.0),
            5.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 38),
        );

        let card = home_card_rect(rect);

        painter.add(
            Shadow {
                offset: [0, 22],
                blur: 50,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(50, 58, 104, 24),
            }
            .as_shape(card, CornerRadius::same(28)),
        );
        painter.rect_filled(card, CornerRadius::same(28), theme::CARD_BG);
        painter.rect_stroke(
            card,
            CornerRadius::same(28),
            Stroke::new(1.0, theme::CARD_BORDER),
            StrokeKind::Inside,
        );

        let emblem_center = center + vec2(0.0, -95.0);
        painter.circle_filled(emblem_center, 102.0, Color32::from_rgb(245, 244, 255));
        painter.circle_stroke(
            emblem_center,
            102.0,
            Stroke::new(1.0, Color32::from_rgb(234, 232, 252)),
        );

        let emblem = Rect::from_center_size(emblem_center, Vec2::splat(78.0));
        painter.add(
            Shadow {
                offset: [0, 12],
                blur: 28,
                spread: 0,
                color: Color32::from_rgba_unmultiplied(85, 70, 222, 76),
            }
            .as_shape(emblem, CornerRadius::same(24)),
        );
        icons::gradient_round_rect(
            &painter,
            emblem,
            24.0,
            Color32::from_rgb(137, 122, 252),
            Color32::from_rgb(86, 70, 220),
        );
        painter.circle_filled(
            emblem.left_top() + vec2(27.0, 27.0),
            17.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 20),
        );
        painter.rect_stroke(
            emblem,
            CornerRadius::same(24),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 48)),
            StrokeKind::Inside,
        );
        icons::paint_sparkle(
            &painter,
            emblem.center() + vec2(-2.0, 0.0),
            17.5,
            Color32::WHITE,
        );
        painter.circle_filled(emblem.center() + vec2(19.0, -19.0), 3.4, theme::MINT);

        paint_welcome_title(&painter, center + vec2(0.0, -17.0));
        painter.text(
            center + vec2(0.0, 46.0),
            Align2::CENTER_CENTER,
            "祝您游玩愉快！",
            theme::regular(22.0),
            theme::TEXT_SECONDARY,
        );

        let steam_label = "从 Steam 启动";
        let smapi_label = "直接启动 SMAPI";
        let steam_size = action_button_size(ui, steam_label, ButtonKind::Primary);
        let smapi_size = action_button_size(ui, smapi_label, ButtonKind::Secondary);
        let button_gap = 12.0;
        let row_left = center.x - (steam_size.x + button_gap + smapi_size.x) / 2.0;
        let row_top = center.y + 128.0 - steam_size.y.max(smapi_size.y) / 2.0;
        let steam_rect = Rect::from_min_size(pos2(row_left, row_top), steam_size);
        let smapi_rect =
            Rect::from_min_size(pos2(steam_rect.right() + button_gap, row_top), smapi_size);
        let smapi_ready = self.smapi_launch_ready();
        let mut action = HomeLaunchAction::None;
        let steam_clicked = ui
            .scope_builder(egui::UiBuilder::new().max_rect(steam_rect), |ui| {
                action_button(
                    ui,
                    Id::unique(HOME_STEAM_BUTTON_ID),
                    steam_label,
                    ButtonKind::Primary,
                    true,
                )
            })
            .inner;
        let smapi_clicked = ui
            .scope_builder(egui::UiBuilder::new().max_rect(smapi_rect), |ui| {
                action_button(
                    ui,
                    Id::unique(HOME_SMAPI_BUTTON_ID),
                    smapi_label,
                    ButtonKind::Secondary,
                    smapi_ready,
                )
            })
            .inner;
        if steam_clicked {
            action = HomeLaunchAction::Steam;
        } else if smapi_clicked {
            action = HomeLaunchAction::Smapi;
        }
        if action != HomeLaunchAction::None {
            self.handle_home_launch(action);
        }

        let (status_text, status_color) = self.home_status();
        let status_rect = Rect::from_min_size(
            pos2(card.left() + 32.0, center.y + 166.0),
            vec2(card.width() - 64.0, 54.0),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(status_rect)
                .layout(Layout::top_down(Align::Center)),
            |ui| {
                ui.add(
                    Label::new(
                        RichText::new(status_text)
                            .font(theme::regular(13.0))
                            .color(status_color),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            },
        );
    }

    fn smapi_launch_ready(&self) -> bool {
        self.launch_game_dir()
            .and_then(stardew::smapi_launcher_path)
            .is_some()
    }

    fn launch_game_dir(&self) -> Option<&Path> {
        self.applied_path
            .as_deref()
            .map(Path::new)
            .filter(|game_dir| stardew::looks_like_game_dir(game_dir))
    }

    fn home_status(&self) -> (String, Color32) {
        if let Some(feedback) = &self.home_feedback {
            return (feedback.text.clone(), feedback.color);
        }
        match self.launch_game_dir() {
            None => (
                "请先在“设置”页配置星露谷游戏目录，才能直接启动 SMAPI。".to_owned(),
                theme::WARNING,
            ),
            Some(game_dir) if stardew::smapi_launcher_path(game_dir).is_none() => (
                "当前游戏目录中未找到 StardewModdingAPI.exe，请先在“设置”页安装 SMAPI。".to_owned(),
                theme::WARNING,
            ),
            Some(_) => (
                "直接启动会在游戏目录中运行 StardewModdingAPI.exe。".to_owned(),
                theme::TEXT_MUTED,
            ),
        }
    }

    fn handle_home_launch(&mut self, action: HomeLaunchAction) {
        let result = match action {
            HomeLaunchAction::None => return,
            HomeLaunchAction::Steam => stardew::launch_stardew_via_steam(),
            HomeLaunchAction::Smapi => match self.launch_game_dir() {
                Some(game_dir) => stardew::launch_smapi(game_dir),
                None => Err("未找到有效的星露谷游戏目录，请先在“设置”页配置游戏路径。".to_owned()),
            },
        };
        self.home_feedback = Some(match result {
            Ok(text) => SmapiFeedback {
                text,
                color: theme::SUCCESS,
            },
            Err(text) => SmapiFeedback {
                text,
                color: theme::DANGER,
            },
        });
    }

    fn settings(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        painter.circle_filled(
            pos2(rect.right() - 12.0, rect.top() + 6.0),
            214.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 10),
        );
        painter.circle_stroke(
            pos2(rect.left() + 32.0, rect.bottom() - 26.0),
            154.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(108, 92, 238, 20)),
        );
        painter.circle_filled(
            pos2(rect.left() + 170.0, rect.bottom() - 64.0),
            5.0,
            Color32::from_rgba_unmultiplied(108, 92, 238, 34),
        );

        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 28.0 } else { 48.0 };
        let top_padding = if compact { 18.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0).clamp(360.0, 720.0);
        let viewport = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top()),
            vec2(width + 18.0, rect.height()),
        );
        let mut action = SettingsAction::None;
        let mut smapi_action = SmapiAction::None;
        let open_game_folder = self
            .applied_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.is_dir());

        let _ = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(viewport)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                let _ = egui::ScrollArea::vertical()
                    .id_salt("settings_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.set_width(width);
                        ui.add_space(top_padding);
                        ui.label(
                            RichText::new("设置")
                                .font(theme::bold(30.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("管理游戏目录、SMAPI、Nexus 与 AI 翻译接口配置。")
                                .font(theme::regular(14.0))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(if compact { 12.0 } else { 18.0 });

                        self.nexus_key.show(ui, compact);
                        ui.add_space(if compact { 10.0 } else { 16.0 });

                        settings_card_frame(compact).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let source = self.path_source;

                            ui.horizontal(|ui| {
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                                let painter = ui.painter();
                                painter.rect_filled(
                                    icon_rect,
                                    CornerRadius::same(12),
                                    Color32::from_rgb(240, 238, 255),
                                );
                                icons::paint_folder_icon(
                                    painter,
                                    icon_rect.center(),
                                    theme::ACCENT,
                                );

                                ui.add_space(2.0);
                                ui.vertical(|ui| {
                                    ui.add_space(1.0);
                                    ui.label(
                                        RichText::new("星露谷路径")
                                            .font(theme::bold(18.0))
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    ui.add_space(2.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(source.caption())
                                                .font(theme::regular(12.5))
                                                .color(theme::TEXT_SECONDARY),
                                        )
                                        .wrap_mode(TextWrapMode::Wrap),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    source_badge(ui, source);
                                });
                            });

                            ui.add_space(if compact { 12.0 } else { 18.0 });
                            let input_id = Id::unique(PATH_INPUT_ID);
                            let input_focused = ui.memory(|memory| memory.has_focus(input_id));
                            let input_frame = Frame::new()
                                .fill(if input_focused {
                                    theme::CARD_BG
                                } else {
                                    theme::FIELD_BG
                                })
                                .stroke(Stroke::new(
                                    if input_focused { 1.5 } else { 1.0 },
                                    if input_focused {
                                        theme::ACCENT
                                    } else {
                                        theme::FIELD_BORDER
                                    },
                                ))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::symmetric(14, 11));
                            input_frame.show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let response = ui.add(
                                    TextEdit::singleline(&mut self.path_input)
                                        .id(input_id)
                                        .frame(Frame::NONE)
                                        .font(theme::regular(15.0))
                                        .text_color(theme::TEXT_PRIMARY)
                                        .hint_text(
                                            RichText::new("输入星露谷游戏根目录")
                                                .font(theme::regular(15.0))
                                                .color(theme::TEXT_MUTED),
                                        )
                                        .margin(Margin::ZERO)
                                        .desired_width(f32::INFINITY)
                                        .align(Align2::LEFT_CENTER)
                                        .char_limit(2048),
                                );
                                if response.changed() {
                                    self.notice = None;
                                }
                                let enter_pressed = ui.input(|input| input.key_pressed(Key::Enter));
                                if enter_pressed && (response.has_focus() || response.lost_focus())
                                {
                                    action = SettingsAction::Save;
                                }
                            });

                            ui.add_space(9.0);
                            let (status_text, status_color) = self.status_message();
                            status_line(ui, &status_text, status_color);
                            ui.add_space(if compact { 10.0 } else { 16.0 });

                            let save_enabled = self.is_path_dirty() && self.installer.is_none();
                            ui.allocate_ui_with_layout(
                                vec2(ui.available_width(), 42.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    if action_button(
                                        ui,
                                        Id::unique(SAVE_BUTTON_ID),
                                        "保存路径",
                                        ButtonKind::Primary,
                                        save_enabled,
                                    ) {
                                        action = SettingsAction::Save;
                                    }
                                    if action_button(
                                        ui,
                                        Id::unique(REDETECT_BUTTON_ID),
                                        "重新检测",
                                        ButtonKind::Secondary,
                                        self.installer.is_none(),
                                    ) {
                                        action = SettingsAction::Redetect;
                                    }
                                    if action_button(
                                        ui,
                                        Id::unique(SETTINGS_OPEN_GAME_FOLDER_BUTTON_ID),
                                        "打开游戏文件夹",
                                        ButtonKind::Secondary,
                                        open_game_folder.is_some(),
                                    ) {
                                        action = SettingsAction::OpenFolder;
                                    }
                                },
                            );

                            ui.add_space(if compact { 14.0 } else { 20.0 });
                            let (divider_rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 1.0),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(
                                divider_rect,
                                CornerRadius::ZERO,
                                theme::DIVIDER,
                            );
                            ui.add_space(if compact { 10.0 } else { 16.0 });
                            ui.label(
                                RichText::new("自动检测结果")
                                    .font(theme::bold(13.0))
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.add_space(7.0);
                            match &self.auto_detected {
                                Some(auto_path) => {
                                    Frame::new()
                                        .fill(theme::FIELD_BG)
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 10))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.add(
                                                Label::new(
                                                    RichText::new(auto_path)
                                                        .font(theme::regular(13.0))
                                                        .color(theme::TEXT_SECONDARY),
                                                )
                                                .wrap_mode(TextWrapMode::Wrap)
                                                .selectable(true),
                                            );
                                        });
                                }
                                None => {
                                    ui.add(
                                        Label::new(
                                            RichText::new(
                                                "未检测到星露谷。你可以在上方手动填写游戏根目录。",
                                            )
                                            .font(theme::regular(13.0))
                                            .color(theme::TEXT_MUTED),
                                        )
                                        .wrap_mode(TextWrapMode::Wrap),
                                    );
                                }
                            }
                        });
                        ui.add_space(if compact { 10.0 } else { 16.0 });
                        self.smapi_card(ui, compact, &mut smapi_action);
                        ui.add_space(if compact { 10.0 } else { 18.0 });
                        self.ai_settings.show(ui, compact);
                        ui.add_space(if compact { 10.0 } else { 18.0 });
                    });
            },
        );

        match action {
            SettingsAction::Save => self.save_path(),
            SettingsAction::Redetect => self.redetect_path(),
            SettingsAction::OpenFolder => match open_game_folder {
                Some(folder) => {
                    if let Err(error) = mods::open_in_file_manager(&folder) {
                        self.notice = Some(SettingsNotice::OpenFailed(error));
                    }
                }
                None => {
                    self.notice = Some(SettingsNotice::OpenFailed(
                        "尚未设置有效的星露谷路径。".to_owned(),
                    ));
                }
            },
            SettingsAction::None => {}
        }
        match smapi_action {
            SmapiAction::Install => self.start_smapi_installer(InstallerPurpose::Install),
            SmapiAction::Uninstall => self.start_smapi_installer(InstallerPurpose::Uninstall),
            SmapiAction::None => {}
        }
    }

    fn smapi_card(&self, ui: &mut Ui, compact: bool, action: &mut SmapiAction) {
        let smapi = self.smapi.as_ref();
        let installed = smapi.is_some_and(|info| info.installed);
        let busy = self.installer.is_some();
        let unavailable_badge = (
            "待检测",
            Color32::from_rgb(103, 114, 137),
            Color32::from_rgb(241, 243, 248),
            Color32::from_rgb(148, 158, 177),
        );
        let installed_badge = (
            "已安装",
            theme::SUCCESS,
            Color32::from_rgb(232, 247, 241),
            Color32::from_rgb(34, 166, 123),
        );
        let missing_badge = (
            "未安装",
            Color32::from_rgb(166, 98, 18),
            Color32::from_rgb(255, 243, 224),
            Color32::from_rgb(221, 152, 58),
        );
        let status_badge = match smapi {
            None => unavailable_badge,
            Some(info) if info.installed => installed_badge,
            Some(_) => missing_badge,
        };
        let default_caption = match smapi {
            None => "请先设置有效的星露谷路径。",
            Some(info) if info.installed => "已安装，可正常加载模组。",
            Some(_) => "未检测到 SMAPI，安装后即可使用。",
        };
        let (caption, caption_color) = if let Some(task) = &self.installer {
            (task.caption(), theme::ACCENT)
        } else if let Some(feedback) = &self.smapi_feedback {
            (feedback.text.clone(), feedback.color)
        } else {
            (default_caption.to_owned(), theme::TEXT_SECONDARY)
        };

        settings_card_frame(compact).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                let painter = ui.painter();
                let (icon_background, icon_color) = if installed {
                    (
                        Color32::from_rgb(232, 247, 241),
                        Color32::from_rgb(28, 152, 112),
                    )
                } else {
                    (Color32::from_rgb(240, 238, 255), theme::ACCENT)
                };
                painter.rect_filled(icon_rect, CornerRadius::same(12), icon_background);
                icons::paint_sparkle(painter, icon_rect.center(), 11.0, icon_color);

                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.add_space(1.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("SMAPI 与游戏版本")
                                .font(theme::bold(18.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        let (label, foreground, background, dot) = status_badge;
                        pill_badge(ui, label, foreground, background, dot);
                    });
                    ui.add_space(2.0);
                    ui.add(
                        Label::new(
                            RichText::new(&caption)
                                .font(theme::regular(12.5))
                                .color(caption_color),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                });
                if smapi.is_some() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (label, kind, next_action) = if installed {
                            ("卸载 SMAPI", ButtonKind::Secondary, SmapiAction::Uninstall)
                        } else {
                            ("安装 SMAPI", ButtonKind::Primary, SmapiAction::Install)
                        };
                        if action_button(
                            ui,
                            Id::unique(SMAPI_INSTALL_BUTTON_ID),
                            label,
                            kind,
                            !busy,
                        ) {
                            *action = next_action;
                        }
                    });
                }
            });

            if let Some(task) = &self.installer {
                ui.add_space(if compact { 8.0 } else { 10.0 });
                progress_bar(ui, task.fraction());
                ui.add_space(if compact { 4.0 } else { 6.0 });
            }

            if let Some(info) = smapi.filter(|info| info.installed) {
                ui.add_space(if compact { 10.0 } else { 14.0 });
                let smapi_version = info.smapi_version.as_deref().unwrap_or("未知");
                let game_version = info.game_version.as_deref().unwrap_or("未知");
                ui.columns(2, |columns| {
                    version_tile(&mut columns[0], "SMAPI 版本", smapi_version);
                    version_tile(&mut columns[1], "游戏版本", game_version);
                });
            }
        });
    }
}

impl LmmApp {
    /// 供 eframe 和无窗口的 egui 测试共同使用的界面入口。
    fn show_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_installer(&ctx);
        self.poll_smapi_change(&ctx);
        self.localization.pump(&ctx);
        self.backup.pump(&ctx, &mut self.mods);
        let saved_key = self.nexus_key.saved_key().map(str::to_owned);
        if self.downloads.pump(&ctx, saved_key.as_deref()) {
            self.current = Page::Download;
            ctx.request_repaint();
        }

        if self.workshop_open {
            let game_dir = self
                .applied_path
                .as_deref()
                .map(Path::new)
                .filter(|directory| stardew::looks_like_game_dir(directory))
                .map(Path::to_path_buf);
            let close_requested = egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    self.workshop
                        .show(ui, rect, game_dir.as_deref(), &mut self.mods)
                })
                .inner;
            if close_requested {
                self.workshop_open = false;
                ctx.request_repaint();
            }
            return;
        }

        let editing_text = ui.memory(|memory| {
            memory.has_focus(Id::unique(PATH_INPUT_ID))
                || memory.has_focus(Id::unique(mods::MODS_SEARCH_INPUT_ID))
        });
        if !editing_text {
            if ui.input(|input| input.key_pressed(Key::ArrowDown)) {
                self.step_page(1);
            }
            if ui.input(|input| input.key_pressed(Key::ArrowUp)) {
                self.step_page(-1);
            }
        }

        egui::Panel::left("navigation")
            .exact_size(theme::SIDEBAR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(theme::SIDEBAR_BG))
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(theme::CONTENT_BG))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                match self.current {
                    Page::Home => self.home(ui, rect),
                    Page::Manage => {
                        if self.manage(ui, rect) {
                            self.current = Page::Settings;
                            ui.ctx().request_repaint();
                        }
                    }
                    Page::Localization => {
                        let ai_config = self.ai_settings.saved_config();
                        if self
                            .localization
                            .show(ui, rect, ai_config.as_ref(), &mut self.mods)
                        {
                            self.current = Page::Settings;
                            ui.ctx().request_repaint();
                        }
                    }
                    Page::Tour => {
                        let key = self.nexus_key.saved_key().map(str::to_owned);
                        if self.browse.show(ui, rect, key.as_deref()) {
                            self.current = Page::Settings;
                            ui.ctx().request_repaint();
                        }
                    }
                    Page::Settings => self.settings(ui, rect),
                    Page::Download => {
                        let key = self.nexus_key.saved_key().map(str::to_owned);
                        if self
                            .downloads
                            .show(ui, rect, key.as_deref(), &mut self.mods)
                        {
                            self.current = Page::Settings;
                            ui.ctx().request_repaint();
                        }
                    }
                    Page::Backup => self.backup.show(ui, rect, &mut self.mods),
                    Page::About => self.about.show(ui, rect),
                }
            });
    }
}

impl eframe::App for LmmApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show_ui(ui);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::CONTENT_BG.to_normalized_gamma_f32()
    }
}

/// 首页卡片在内容区内居中，宽高随窗口收敛，保持四周留白。
fn home_card_rect(content: Rect) -> Rect {
    let width = (content.width() - 96.0)
        .clamp(420.0, 620.0)
        .min(content.width() - 32.0);
    let height = 480.0_f32.min(content.height() - 48.0);
    Rect::from_center_size(content.center(), vec2(width, height))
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

fn config_check_row(ui: &mut Ui, label: &str, ready: bool, value: &str) {
    Frame::new()
        .fill(theme::FIELD_BG)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot_rect, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
                let color = if ready {
                    theme::SUCCESS
                } else {
                    theme::WARNING
                };
                ui.painter().circle_filled(
                    pos2(dot_rect.left() + 4.0, dot_rect.center().y),
                    3.0,
                    color,
                );
                ui.label(
                    RichText::new(label)
                        .font(theme::regular(13.0))
                        .color(theme::TEXT_SECONDARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(value).font(theme::bold(13.0)).color(color));
                });
            });
        });
}

fn progress_bar(ui: &mut Ui, fraction: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let radius = CornerRadius::same(3);
    let painter = ui.painter();
    painter.rect_filled(rect, radius, Color32::from_rgb(233, 236, 247));
    let filled_width = rect.width() * fraction.clamp(0.0, 1.0);
    if filled_width > 0.5 {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(filled_width, rect.height())),
            radius,
            theme::ACCENT,
        );
    }
}

pub(crate) fn settings_card_frame(compact: bool) -> Frame {
    Frame::new()
        .fill(theme::CARD_BG)
        .stroke(Stroke::new(1.0, theme::CARD_BORDER))
        .corner_radius(CornerRadius::same(24))
        .inner_margin(Margin::same(if compact { 18 } else { 28 }))
        .shadow(Shadow {
            offset: [0, 18],
            blur: 44,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(50, 58, 104, 22),
        })
}

fn version_tile(ui: &mut Ui, label: &str, value: &str) {
    Frame::new()
        .fill(theme::FIELD_BG)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(label)
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(3.0);
            ui.label(
                RichText::new(value)
                    .font(theme::bold(16.0))
                    .color(theme::TEXT_PRIMARY),
            );
        });
}

pub(crate) fn pill_badge(
    ui: &mut Ui,
    label: &str,
    foreground: Color32,
    background: Color32,
    dot: Color32,
) {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), theme::regular(12.5), foreground);
    let width = 12.0 + 6.0 + 6.0 + galley.size().x + 12.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(14), background);
    painter.circle_filled(pos2(rect.left() + 13.0, rect.center().y), 3.0, dot);
    painter.galley(
        pos2(rect.left() + 22.0, rect.center().y - galley.size().y / 2.0),
        galley,
        foreground,
    );
}

fn source_badge(ui: &mut Ui, source: PathSource) {
    let (label, foreground, background, dot) = source.badge_style();
    pill_badge(ui, label, foreground, background, dot);
}

pub(crate) fn action_button_size(ui: &Ui, label: &str, kind: ButtonKind) -> Vec2 {
    let label_font = match kind {
        ButtonKind::Primary => theme::bold(14.0),
        ButtonKind::Secondary => theme::regular(14.0),
    };
    let label_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), label_font, Color32::BLACK)
        .size()
        .x;
    let base_width = match kind {
        ButtonKind::Primary => 112.0,
        ButtonKind::Secondary => 104.0,
    };
    vec2((label_width + 40.0).max(base_width), 42.0)
}

pub(crate) fn action_button(
    ui: &mut Ui,
    id: Id,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> bool {
    let desired = action_button_size(ui, label, kind);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };

    let keyboard_activate = enabled
        && response.has_focus()
        && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space));
    let clicked = enabled && (response.clicked() || keyboard_activate);
    let hover_t = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        enabled && response.hovered(),
        0.10,
    );
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    let radius: u8 = 11;

    match kind {
        ButtonKind::Primary if enabled => {
            if hover_t > 0.01 {
                painter.add(
                    Shadow {
                        offset: [0, 6],
                        blur: 16,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(
                            78,
                            63,
                            208,
                            (58.0 * hover_t).round() as u8,
                        ),
                    }
                    .as_shape(rect, CornerRadius::same(radius)),
                );
            }
            let fill = if pressed {
                theme::ACCENT_DEEP
            } else {
                theme::mix(theme::ACCENT, theme::ACCENT_LIGHT, hover_t * 0.45)
            };
            painter.rect_filled(rect, CornerRadius::same(radius), fill);
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 30)),
                StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::bold(14.0),
                Color32::WHITE,
            );
        }
        ButtonKind::Primary => {
            painter.rect_filled(
                rect,
                CornerRadius::same(radius),
                Color32::from_rgb(217, 221, 234),
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::bold(14.0),
                Color32::from_rgba_unmultiplied(255, 255, 255, 220),
            );
        }
        ButtonKind::Secondary if enabled => {
            let mut fill = theme::mix(Color32::WHITE, Color32::from_rgb(242, 244, 250), hover_t);
            if pressed {
                fill = Color32::from_rgb(235, 238, 248);
            }
            painter.rect_filled(rect, CornerRadius::same(radius), fill);
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius),
                Stroke::new(
                    1.0,
                    theme::mix(
                        theme::FIELD_BORDER,
                        Color32::from_rgb(196, 203, 222),
                        hover_t,
                    ),
                ),
                StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::regular(14.0),
                theme::TEXT_PRIMARY,
            );
        }
        ButtonKind::Secondary => {
            painter.rect_filled(
                rect,
                CornerRadius::same(radius),
                Color32::from_rgb(247, 248, 251),
            );
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius),
                Stroke::new(1.0, Color32::from_rgb(229, 232, 240)),
                StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::regular(14.0),
                Color32::from_rgb(168, 177, 196),
            );
        }
    }

    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(radius + 2),
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(132, 117, 250, 180)),
            StrokeKind::Outside,
        );
    }
    clicked
}

/// “欢迎使用LMM”：中文使用主文字色，“LMM”使用品牌强调色，整体水平居中。
fn paint_welcome_title(painter: &egui::Painter, center: Pos2) {
    let font = theme::bold(46.0);
    let welcome = painter.layout_no_wrap("欢迎使用".to_owned(), font.clone(), theme::TEXT_PRIMARY);
    let brand = painter.layout_no_wrap("LMM".to_owned(), font, theme::ACCENT);
    let spacing = 5.0;
    let total_width = welcome.size().x + spacing + brand.size().x;
    let top = center.y - welcome.size().y.max(brand.size().y) / 2.0;
    let start_x = center.x - total_width / 2.0;

    painter.galley(pos2(start_x, top), welcome.clone(), theme::TEXT_PRIMARY);
    painter.galley(
        pos2(start_x + welcome.size().x + spacing, top),
        brand.clone(),
        theme::ACCENT,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "lmm-app-test-{}-{label}-{nonce}-{}",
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

    fn make_game_dir(root: &Path) -> String {
        let game = root.join(stardew::STARDEW_FOLDER);
        fs::create_dir_all(&game).expect("create game dir");
        fs::write(game.join("Stardew Valley.exe"), b"").expect("write fake exe");
        game.to_string_lossy().into_owned()
    }

    fn install_fake_smapi(game: &str) {
        let game = Path::new(game);
        let internal = game.join("smapi-internal");
        fs::create_dir_all(&internal).expect("create smapi-internal");
        fs::write(internal.join("config.json"), b"{}").expect("write fake smapi config");
        fs::write(game.join("StardewModdingAPI.exe"), b"").expect("write fake smapi exe");
    }

    fn run_frame(
        ctx: &egui::Context,
        app: &mut LmmApp,
        events: Vec<Event>,
        time: f64,
    ) -> Vec<String> {
        run_frame_with_height(ctx, app, events, time, 1000.0)
    }

    fn run_frame_with_height(
        ctx: &egui::Context,
        app: &mut LmmApp,
        events: Vec<Event>,
        time: f64,
        height: f32,
    ) -> Vec<String> {
        let input = RawInput {
            // 使用较高的测试视口，让设置页三张卡片都完整渲染；窗口布局另有截图验证。
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, height))),
            events,
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.show_ui(ui));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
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

    fn pointer_button(position: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click_at(ctx: &egui::Context, app: &mut LmmApp, target: Pos2, time: f64) {
        run_frame(ctx, app, vec![Event::PointerMoved(target)], time);
        run_frame(ctx, app, vec![pointer_button(target, true)], time + 0.05);
        run_frame(ctx, app, vec![pointer_button(target, false)], time + 0.10);
        run_frame(ctx, app, Vec::new(), time + 0.25);
    }

    fn nav_center(page: Page) -> Pos2 {
        let (item_height, item_gap) = navigation_metrics(1000.0);
        pos2(
            theme::SIDEBAR_WIDTH / 2.0,
            NAV_START_Y + page.index() as f32 * (item_height + item_gap) + item_height / 2.0,
        )
    }

    #[test]
    fn navigation_matches_the_requested_order() {
        let labels: Vec<&str> = Page::ALL.iter().map(|page| page.label()).collect();
        assert_eq!(
            labels,
            [
                "首页", "管理", "汉化", "游览", "下载", "备份", "关于", "设置"
            ]
        );
    }

    #[test]
    fn compact_navigation_fits_all_pages_above_the_footer() {
        let (item_height, item_gap) = navigation_metrics(600.0);
        let last_bottom =
            NAV_START_Y + (Page::ALL.len() - 1) as f32 * (item_height + item_gap) + item_height;
        assert!(
            last_bottom <= 600.0 - 62.0 - 10.0,
            "last nav item bottom = {last_bottom}"
        );
        let sidebar = Rect::from_min_size(Pos2::ZERO, vec2(theme::SIDEBAR_WIDTH, 600.0));
        let workshop = workshop_entry_rect(sidebar);
        assert!(
            last_bottom <= workshop.top() - 1.0,
            "workshop entry overlaps navigation: nav bottom = {last_bottom}, entry top = {}",
            workshop.top()
        );
        assert!(workshop.bottom() <= 600.0 - 62.0);
    }

    #[test]
    fn localization_page_is_reachable_from_navigation_and_offers_scan() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::default();
        run_frame(&ctx, &mut app, Vec::new(), 0.0);
        click_at(&ctx, &mut app, nav_center(Page::Localization), 0.5);
        assert_eq!(app.current_page(), Page::Localization);
        let texts = run_frame(&ctx, &mut app, Vec::new(), 1.0);
        for expected in ["汉化", "扫描模组 i18n", "扫描模组", "尚未配置 AI 翻译接口"]
        {
            assert!(
                texts.iter().any(|text| text.contains(expected)),
                "missing {expected:?} in {texts:#?}"
            );
        }
        assert!(texts.iter().any(|text| text.starts_with("尚未扫描")));
        assert!(!texts.iter().any(|text| text == "欢迎使用"));
    }

    #[test]
    fn backup_page_shows_export_and_import_controls() {
        let temp = TempDir::new("backup-page");
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::Backup,
            mods: ModManager::from_root(temp.0.join("LMManager")),
            ..LmmApp::default()
        };
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        for expected in [
            "备份",
            "模组库压缩包",
            "导出模组库",
            "导入压缩包…",
            "备份文件夹",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        assert!(!texts.iter().any(|text| text == "欢迎使用"));
    }

    #[test]
    fn about_page_shows_version_capabilities_and_data_directory() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::About,
            ..LmmApp::default()
        };
        let texts = run_frame_with_height(&ctx, &mut app, Vec::new(), 0.0, 1400.0);
        for expected in [
            "关于",
            "LMM",
            "星露谷模组管理器",
            "能做什么",
            "模组库管理",
            "下载与导入",
            "备份与恢复",
            "AI 汉化",
            "数据留在本机",
            "打开数据文件夹",
            "制作与技术",
            "Noto Sans SC · SIL OFL 1.1",
            "SMAPI 官网 ↗",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        let version = format!("v{}", env!("CARGO_PKG_VERSION"));
        assert!(
            texts.iter().any(|text| text == &version),
            "missing version {version:?} in {texts:#?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text.contains("Rust · eframe / egui"))
        );
        assert!(texts.iter().any(|text| text.contains("LMManager")));
        assert!(
            ctx.read_response(Id::unique(crate::about::OPEN_DATA_FOLDER_BUTTON_ID))
                .is_some()
        );
        assert!(!texts.iter().any(|text| text == "欢迎使用"));
    }

    #[test]
    fn workshop_entry_opens_whole_window_builder_and_back_restores_navigation() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::default();
        run_frame(&ctx, &mut app, Vec::new(), 0.0);
        let entry = ctx
            .read_response(Id::unique(WORKSHOP_ENTRY_BUTTON_ID))
            .expect("workshop entry")
            .rect;
        click_at(&ctx, &mut app, entry.center(), 0.5);
        assert!(app.workshop_open);
        let texts = run_frame(&ctx, &mut app, Vec::new(), 1.1);
        for expected in [
            "制作工坊",
            "把图片变成 Content Patcher 内容包",
            "第 1 步 · 作品信息",
            "第 2 步 · 选择要替换的游戏素材",
            "作品清单",
            "生成模组",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        for hidden in ["导航", "首页", "游览", "备份", "关于"] {
            assert!(
                !texts.iter().any(|text| text == hidden),
                "navigation should be hidden, found {hidden:?}"
            );
        }
        let back = ctx
            .read_response(Id::unique(crate::workshop::WORKSHOP_BACK_BUTTON_ID))
            .expect("workshop back button")
            .rect;
        assert!(back.left() < theme::SIDEBAR_WIDTH);
        click_at(&ctx, &mut app, back.center(), 2.0);
        assert!(!app.workshop_open);
        let texts = run_frame(&ctx, &mut app, Vec::new(), 3.0);
        assert!(texts.iter().any(|text| text == "导航"));
        assert!(texts.iter().any(|text| text == "首页"));
    }

    #[test]
    fn settings_page_includes_ai_translation_interface_configuration() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::Settings,
            ..LmmApp::default()
        };
        let texts = run_frame_with_height(&ctx, &mut app, Vec::new(), 0.0, 2400.0);
        for expected in [
            "AI 翻译接口",
            "接口类型",
            "OpenAI 兼容",
            "Anthropic 兼容",
            "接口地址（Base URL）",
            "模型名称",
            "API Key",
            "保存 AI 配置",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
    }

    #[test]
    fn brand_padding_is_symmetric_within_a_compact_sidebar() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::default();
        run_frame(&ctx, &mut app, Vec::new(), 0.0);
        let subtitle_width = ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    BRAND_SUBTITLE.to_owned(),
                    theme::regular(11.5),
                    Color32::BLACK,
                )
                .size()
                .x
        });
        let left_padding = SIDEBAR_GUTTER;
        let right_padding = theme::SIDEBAR_WIDTH
            - (SIDEBAR_GUTTER + BRAND_LOGO_SIZE + BRAND_TEXT_GAP + subtitle_width);
        assert!(
            (left_padding - right_padding).abs() <= 0.5,
            "left={left_padding}, right={right_padding}"
        );
        const { assert!(theme::SIDEBAR_WIDTH <= 208.0) };
    }

    #[test]
    fn app_starts_on_home() {
        assert_eq!(LmmApp::default().current_page(), Page::Home);
    }

    #[test]
    fn stepping_wraps_around_both_ends() {
        let mut app = LmmApp::default();
        app.step_page(-1);
        assert_eq!(app.current_page(), Page::Settings);
        app.step_page(1);
        assert_eq!(app.current_page(), Page::Home);
        app.step_page(1);
        assert_eq!(app.current_page(), Page::Manage);
    }

    #[test]
    fn every_page_has_a_unique_id_and_index() {
        for (index, page) in Page::ALL.iter().enumerate() {
            assert_eq!(page.index(), index);
            assert!(
                Page::ALL
                    .iter()
                    .filter(|other| other.id() == page.id())
                    .count()
                    == 1
            );
        }
    }

    #[test]
    fn home_card_is_centered_in_the_content_area() {
        let content = Rect::from_min_size(
            pos2(theme::SIDEBAR_WIDTH, 0.0),
            vec2(1120.0 - theme::SIDEBAR_WIDTH, 720.0),
        );
        let card = home_card_rect(content);
        assert_eq!(card.center(), content.center());
        assert!(card.left() > content.left());
        assert!(card.right() < content.right());
        assert!(card.top() > content.top());
        assert!(card.bottom() < content.bottom());
    }

    #[test]
    fn home_offers_steam_and_direct_smapi_launch_controls() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::default();
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(texts.iter().any(|text| text == "从 Steam 启动"));
        assert!(texts.iter().any(|text| text == "直接启动 SMAPI"));
        assert!(
            texts
                .iter()
                .any(|text| text.contains("请先在“设置”页配置星露谷游戏目录"))
        );

        let content = Rect::from_min_size(
            pos2(theme::SIDEBAR_WIDTH, 0.0),
            vec2(1120.0 - theme::SIDEBAR_WIDTH, 1000.0),
        );
        let card = home_card_rect(content);
        let steam = ctx
            .read_response(Id::unique(HOME_STEAM_BUTTON_ID))
            .expect("home Steam launch button");
        let smapi = ctx
            .read_response(Id::unique(HOME_SMAPI_BUTTON_ID))
            .expect("home SMAPI launch button");
        assert!(card.contains_rect(steam.rect));
        assert!(card.contains_rect(smapi.rect));
        assert!(steam.rect.right() < smapi.rect.left());
        assert!((steam.rect.center().y - smapi.rect.center().y).abs() < 0.5);

        assert!(!app.smapi_launch_ready());
        let disabled_smapi = smapi.rect.center();
        click_at(&ctx, &mut app, disabled_smapi, 1.0);
        assert!(
            app.home_feedback.is_none(),
            "disabled direct-launch button must not attempt to start SMAPI"
        );

        let temp = TempDir::new("home-launch");
        let game = make_game_dir(&temp.0.join("steamapps"));
        app.path_input = game.clone();
        app.applied_path = Some(game.clone());
        app.path_source = PathSource::Manual;
        app.refresh_smapi();
        let texts = run_frame(&ctx, &mut app, Vec::new(), 1.5);
        assert!(
            texts
                .iter()
                .any(|text| text.contains("当前游戏目录中未找到 StardewModdingAPI.exe"))
        );
        assert!(!app.smapi_launch_ready());

        install_fake_smapi(&game);
        let texts = run_frame(&ctx, &mut app, Vec::new(), 2.0);
        assert!(app.smapi_launch_ready());
        assert!(
            texts
                .iter()
                .any(|text| text == "直接启动会在游戏目录中运行 StardewModdingAPI.exe。")
        );

        // 空的可执行文件不能被系统启动，用它确认按钮已进入启动流程并显示失败反馈。
        let smapi_rect = ctx
            .read_response(Id::unique(HOME_SMAPI_BUTTON_ID))
            .expect("enabled SMAPI launch button")
            .rect;
        click_at(&ctx, &mut app, smapi_rect.center(), 2.5);
        let feedback = app.home_feedback.as_ref().expect("launch failure feedback");
        assert_eq!(feedback.color, theme::DANGER);
        assert!(
            feedback
                .text
                .starts_with("无法启动 StardewModdingAPI.exe：")
        );
        let feedback_text = feedback.text.clone();
        let texts = run_frame(&ctx, &mut app, Vec::new(), 3.0);
        assert!(texts.iter().any(|text| text == &feedback_text));
    }

    #[test]
    fn pointer_clicks_switch_pages_and_only_home_has_content() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let temp = TempDir::new("page-switch");
        let mut app = LmmApp {
            mods: ModManager::from_root(temp.0.join("LMManager")),
            ..LmmApp::default()
        };

        let home_texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(home_texts.iter().any(|text| text == "星露谷mod管理器"));
        assert!(home_texts.iter().any(|text| text == "欢迎使用"));
        assert!(home_texts.iter().any(|text| text == "祝您游玩愉快！"));

        click_at(&ctx, &mut app, nav_center(Page::Manage), 1.0);
        assert_eq!(app.current_page(), Page::Manage);
        let blank_texts = run_frame(&ctx, &mut app, Vec::new(), 2.0);
        assert!(blank_texts.iter().any(|text| text == "导航"));
        assert!(blank_texts.iter().any(|text| text == "管理"));
        assert!(!blank_texts.iter().any(|text| text == "欢迎使用"));
        assert!(!blank_texts.iter().any(|text| text == "祝您游玩愉快！"));

        // “备份”和“关于”位于导航的后半段。
        click_at(&ctx, &mut app, nav_center(Page::Backup), 2.5);
        assert_eq!(app.current_page(), Page::Backup);
        click_at(&ctx, &mut app, nav_center(Page::About), 3.0);
        assert_eq!(app.current_page(), Page::About);

        // 点击“首页”后欢迎内容恢复。
        click_at(&ctx, &mut app, nav_center(Page::Home), 4.0);
        assert_eq!(app.current_page(), Page::Home);
        let home_again = run_frame(&ctx, &mut app, Vec::new(), 5.0);
        assert!(home_again.iter().any(|text| text == "欢迎使用"));
        assert!(home_again.iter().any(|text| text == "祝您游玩愉快！"));

        // 最后一项“设置”不再是空白页。
        click_at(&ctx, &mut app, nav_center(Page::Settings), 6.0);
        assert_eq!(app.current_page(), Page::Settings);
        let settings_texts = run_frame(&ctx, &mut app, Vec::new(), 7.0);
        assert!(settings_texts.iter().any(|text| text == "设置"));
        assert!(settings_texts.iter().any(|text| text == "星露谷路径"));
    }

    #[test]
    fn tour_page_reminds_user_to_configure_nexus_key_in_settings() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::Tour,
            ..LmmApp::default()
        };
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(texts.iter().any(|text| text == "游览"));
        assert!(texts.iter().any(|text| text == "尚未配置 Nexus API Key"));
        assert!(texts.iter().any(|text| text == "前往设置"));
        assert!(!texts.iter().any(|text| text == "保存并加载"));
    }

    #[test]
    fn download_page_shows_nexus_one_click_download_setup() {
        let temp = TempDir::new("download-page-app");
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::Download,
            mods: ModManager::from_root(temp.0.join("LMManager")),
            ..LmmApp::default()
        };
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        for expected in [
            "下载",
            "Nexus 一键下载",
            "Mod manager download",
            "当前 nxm:// 处理程序",
            "还没有下载任务",
        ] {
            assert!(
                texts
                    .iter()
                    .any(|text| text == expected || text.contains(expected)),
                "missing text {expected:?} in {texts:#?}"
            );
        }
    }

    #[test]
    fn manage_page_reminds_for_missing_game_and_smapi_and_opens_settings() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::Manage,
            ..LmmApp::default()
        };
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        for expected in [
            "管理",
            "请先完成基础配置",
            "星露谷游戏目录",
            "未配置",
            "SMAPI",
            "未安装",
            "前往设置",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(
            texts
                .iter()
                .any(|text| text.contains("还没有配置星露谷游戏目录，也没有安装 SMAPI"))
        );

        let go_settings = ctx
            .read_response(Id::unique(MANAGE_GO_SETTINGS_BUTTON_ID))
            .expect("Manage page go-to-settings button")
            .rect;
        click_at(&ctx, &mut app, go_settings.center(), 1.0);
        assert_eq!(app.current_page(), Page::Settings);
    }

    #[test]
    fn manage_page_only_asks_for_the_missing_configuration() {
        let temp = TempDir::new("manage-reminder");
        let game = make_game_dir(&temp.0.join("game"));
        let ctx = egui::Context::default();
        theme::configure(&ctx);

        let mut no_smapi = LmmApp::from_paths(None, Some(game.clone()), None);
        no_smapi.current = Page::Manage;
        let texts = run_frame(&ctx, &mut no_smapi, Vec::new(), 0.0);
        assert!(texts.iter().any(|text| text == "已配置"));
        assert!(texts.iter().any(|text| text == "未安装"));
        assert!(texts.iter().any(|text| text.contains("尚未安装 SMAPI")));

        install_fake_smapi(&game);
        let mut ready = LmmApp::from_paths(None, Some(game), None);
        ready.current = Page::Manage;
        ready.mods = ModManager::from_root(temp.0.join("manager-ready"));
        let texts = run_frame(&ctx, &mut ready, Vec::new(), 0.0);
        assert!(!texts.iter().any(|text| text == "请先完成基础配置"));
        assert!(!texts.iter().any(|text| text == "前往设置"));
        assert!(texts.iter().any(|text| text == "模组库"));
        assert!(texts.iter().any(|text| text.contains("模组库还是空的")));
    }

    #[test]
    fn settings_page_shows_the_detected_path_and_editable_field() {
        let temp = TempDir::new("settings-ui");
        let auto_path = make_game_dir(&temp.0.join("auto"));
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(None, Some(auto_path.clone()), None);
        app.current = Page::Settings;

        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        for expected in [
            "设置",
            "星露谷路径",
            "自动检测",
            "已自动检测，可直接修改并保存。",
            "自动检测结果",
            "SMAPI 与游戏版本",
            "未检测到 SMAPI，安装后即可使用。",
            "安装 SMAPI",
            "打开游戏文件夹",
            auto_path.as_str(),
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert_eq!(app.path_source, PathSource::Auto);
        assert!(ctx.read_response(Id::unique(PATH_INPUT_ID)).is_some());
        assert!(ctx.read_response(Id::unique(SAVE_BUTTON_ID)).is_some());
        assert!(ctx.read_response(Id::unique(REDETECT_BUTTON_ID)).is_some());
        assert!(
            ctx.read_response(Id::unique(SETTINGS_OPEN_GAME_FOLDER_BUTTON_ID))
                .is_some()
        );
        assert!(
            ctx.read_response(Id::unique(SMAPI_INSTALL_BUTTON_ID))
                .is_some()
        );
    }

    #[test]
    fn not_installed_smapi_shows_install_button() {
        let temp = TempDir::new("smapi-install");
        let game = make_game_dir(&temp.0.join("game"));
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(None, Some(game), None);
        app.current = Page::Settings;

        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(
            texts
                .iter()
                .any(|text| text == "未检测到 SMAPI，安装后即可使用。")
        );
        assert!(texts.iter().any(|text| text == "安装 SMAPI"));
        assert!(texts.iter().any(|text| text == "未安装"));
        assert!(!texts.iter().any(|text| text == "SMAPI 版本"));
        assert!(!texts.iter().any(|text| text == "卸载 SMAPI"));
        assert!(app.smapi.as_ref().is_some_and(|info| !info.installed));
        assert!(
            ctx.read_response(Id::unique(SMAPI_INSTALL_BUTTON_ID))
                .is_some()
        );
    }

    #[test]
    fn installed_smapi_shows_smapi_version_and_game_version() {
        let temp = TempDir::new("smapi-installed");
        let game = make_game_dir(&temp.0.join("game"));
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(None, Some(game), None);
        app.current = Page::Settings;
        app.smapi = Some(stardew::SmapiInstallation {
            installed: true,
            smapi_version: Some("4.5.2".to_owned()),
            game_version: Some("1.6.15.24356".to_owned()),
        });

        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        for expected in [
            "SMAPI 与游戏版本",
            "已安装，可正常加载模组。",
            "已安装",
            "卸载 SMAPI",
            "SMAPI 版本",
            "游戏版本",
            "4.5.2",
            "1.6.15.24356",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(
            ctx.read_response(Id::unique(SMAPI_INSTALL_BUTTON_ID))
                .is_some()
        );
    }

    #[test]
    fn installer_progress_completion_and_install_refresh_are_reflected_in_the_ui() {
        let temp = TempDir::new("installer-install-flow");
        let game = make_game_dir(&temp.0.join("game"));
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(None, Some(game.clone()), None);
        app.current = Page::Settings;

        let (sender, receiver) = std::sync::mpsc::channel();
        app.begin_installer(InstallerPurpose::Install, receiver);
        assert!(app.installer.is_some());

        sender
            .send(InstallerEvent::Progress(InstallerProgress::Resolving))
            .expect("send resolving");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(texts.iter().any(|text| text == "正在获取 SMAPI 最新版本…"));

        sender
            .send(InstallerEvent::Progress(InstallerProgress::Downloading {
                version: "4.5.2".to_owned(),
                received: 21 * 1024 * 1024,
                total: Some(42 * 1024 * 1024),
            }))
            .expect("send downloading");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.1);
        assert!(
            texts
                .iter()
                .any(|text| text == "正在下载 SMAPI 4.5.2（50%，21.0 MB）…")
        );

        sender
            .send(InstallerEvent::Progress(InstallerProgress::Extracting {
                version: "4.5.2".to_owned(),
            }))
            .expect("send extracting");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.2);
        assert!(texts.iter().any(|text| text == "正在解压 SMAPI 安装包…"));

        sender
            .send(InstallerEvent::Progress(InstallerProgress::Launching {
                version: "4.5.2".to_owned(),
            }))
            .expect("send launching");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.3);
        assert!(texts.iter().any(|text| text == "正在启动 SMAPI 安装程序…"));

        sender
            .send(InstallerEvent::Finished(Ok(InstallerOutcome {
                version: "4.5.2".to_owned(),
                script: "test installer script".to_owned(),
            })))
            .expect("send finished");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.4);
        assert!(app.installer.is_none());
        assert_eq!(app.smapi_watch_from, Some(false));
        assert!(
            texts
                .iter()
                .any(|text| text.contains("已启动 SMAPI 4.5.2 安装程序"))
        );
        assert!(texts.iter().any(|text| text.contains("安装选项")));

        // 模拟用户在 SMAPI 安装窗口中完成安装，随后程序自动刷新状态。
        install_fake_smapi(&game);
        app.next_smapi_scan = Some(Instant::now());
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.5);
        assert!(app.smapi.as_ref().is_some_and(|info| info.installed));
        assert_eq!(app.smapi_watch_from, None);
        assert!(app.smapi_feedback.is_none());
        assert!(texts.iter().any(|text| text == "已安装"));
        assert!(texts.iter().any(|text| text == "卸载 SMAPI"));
        assert!(!texts.iter().any(|text| text == "安装 SMAPI"));
    }

    #[test]
    fn installer_failure_is_reported_and_does_not_change_smapi_state() {
        let temp = TempDir::new("installer-failure");
        let game = make_game_dir(&temp.0.join("game"));
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(None, Some(game), None);
        app.current = Page::Settings;
        let (sender, receiver) = std::sync::mpsc::channel();
        app.begin_installer(InstallerPurpose::Install, receiver);
        sender
            .send(InstallerEvent::Finished(Err("网络不可用".to_owned())))
            .expect("send failure");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);

        assert!(app.installer.is_none());
        assert!(app.smapi.as_ref().is_some_and(|info| !info.installed));
        assert_eq!(
            app.smapi_feedback
                .as_ref()
                .map(|feedback| feedback.text.as_str()),
            Some("无法打开 SMAPI 安装程序：网络不可用")
        );
        assert!(
            texts
                .iter()
                .any(|text| text == "无法打开 SMAPI 安装程序：网络不可用")
        );
    }

    #[test]
    fn uninstall_flow_uses_the_script_and_returns_to_not_installed_after_removal() {
        let temp = TempDir::new("installer-uninstall-flow");
        let game = make_game_dir(&temp.0.join("game"));
        install_fake_smapi(&game);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(None, Some(game.clone()), None);
        app.current = Page::Settings;
        run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(app.smapi.as_ref().is_some_and(|info| info.installed));

        let (sender, receiver) = std::sync::mpsc::channel();
        app.begin_installer(InstallerPurpose::Uninstall, receiver);
        sender
            .send(InstallerEvent::Finished(Ok(InstallerOutcome {
                version: "4.5.2".to_owned(),
                script: "test installer script".to_owned(),
            })))
            .expect("send finished");
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.1);
        assert_eq!(app.smapi_watch_from, Some(true));
        assert!(texts.iter().any(|text| text.contains("卸载选项")));

        fs::remove_file(Path::new(&game).join("StardewModdingAPI.exe")).expect("remove fake smapi");
        app.next_smapi_scan = Some(Instant::now());
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.2);
        assert!(app.smapi.as_ref().is_some_and(|info| !info.installed));
        assert!(texts.iter().any(|text| text == "安装 SMAPI"));
        assert!(
            texts
                .iter()
                .any(|text| text == "未检测到 SMAPI，安装后即可使用。")
        );
        assert!(!texts.iter().any(|text| text == "卸载 SMAPI"));
    }

    #[test]
    fn changing_the_active_path_refreshes_smapi_status() {
        let temp = TempDir::new("smapi-refresh");
        let auto_path = make_game_dir(&temp.0.join("auto"));
        let manual_path = make_game_dir(&temp.0.join("manual"));
        install_fake_smapi(&manual_path);
        let config_file = temp.0.join("config").join("game_path.txt");
        let mut app = LmmApp::from_paths(Some(config_file), Some(auto_path.clone()), None);
        assert!(app.smapi.as_ref().is_some_and(|info| !info.installed));

        app.path_input = manual_path;
        app.save_path();
        assert!(app.smapi.as_ref().is_some_and(|info| info.installed));

        app.path_input.clear();
        app.save_path();
        assert_eq!(app.path_source, PathSource::Auto);
        assert_eq!(app.path_input, auto_path);
        assert!(app.smapi.as_ref().is_some_and(|info| !info.installed));
    }

    #[test]
    fn missing_game_path_waits_for_a_valid_directory_instead_of_installing() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp {
            current: Page::Settings,
            ..LmmApp::default()
        };
        let texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);

        assert!(
            texts
                .iter()
                .any(|text| text == "请先设置有效的星露谷路径。")
        );
        assert!(texts.iter().any(|text| text == "待检测"));
        assert!(!texts.iter().any(|text| text == "安装 SMAPI"));
        assert!(
            ctx.read_response(Id::unique(SMAPI_INSTALL_BUTTON_ID))
                .is_none()
        );
    }

    #[test]
    fn saving_manual_path_persists_and_empty_input_restores_auto() {
        let temp = TempDir::new("settings-save");
        let auto_path = make_game_dir(&temp.0.join("auto"));
        let manual_path = make_game_dir(&temp.0.join("manual"));
        let config_file = temp.0.join("config").join("game_path.txt");
        let mut app = LmmApp::from_paths(Some(config_file.clone()), Some(auto_path.clone()), None);

        app.path_input = format!("  \"{manual_path}\"  ");
        assert!(app.is_path_dirty());
        app.save_path();
        assert_eq!(app.path_source, PathSource::Manual);
        assert_eq!(app.path_input, manual_path);
        assert_eq!(app.applied_path.as_deref(), Some(manual_path.as_str()));
        assert_eq!(app.notice, Some(SettingsNotice::Saved));
        assert_eq!(
            stardew::read_manual_path_from(&config_file).as_deref(),
            Some(manual_path.as_str())
        );

        app.path_input.clear();
        app.save_path();
        assert_eq!(app.path_source, PathSource::Auto);
        assert_eq!(app.path_input, auto_path);
        assert_eq!(app.applied_path.as_deref(), Some(auto_path.as_str()));
        assert_eq!(app.notice, Some(SettingsNotice::RestoredAuto));
        assert_eq!(stardew::read_manual_path_from(&config_file), None);

        let invalid_path = temp.0.join("not-a-game").to_string_lossy().into_owned();
        app.path_input = invalid_path.clone();
        app.save_path();
        assert_eq!(app.path_source, PathSource::Manual);
        assert_eq!(app.notice, Some(SettingsNotice::SavedInvalid));
        assert_eq!(
            stardew::read_manual_path_from(&config_file).as_deref(),
            Some(invalid_path.as_str())
        );
    }

    #[test]
    fn redetection_replaces_manual_path_but_failure_keeps_it() {
        let temp = TempDir::new("settings-redetect");
        let old_auto = make_game_dir(&temp.0.join("auto-old"));
        let new_auto = make_game_dir(&temp.0.join("auto-new"));
        let manual_path = make_game_dir(&temp.0.join("manual"));
        let config_file = temp.0.join("config").join("game_path.txt");
        stardew::write_manual_path_to(&config_file, Some(&manual_path))
            .expect("seed manual config");
        let mut app = LmmApp::from_paths(
            Some(config_file.clone()),
            Some(old_auto),
            Some(manual_path.clone()),
        );

        app.apply_detection_result(Some(new_auto.clone()));
        assert_eq!(app.path_source, PathSource::Auto);
        assert_eq!(app.path_input, new_auto);
        assert_eq!(app.applied_path.as_deref(), Some(new_auto.as_str()));
        assert_eq!(app.notice, Some(SettingsNotice::AutoApplied));
        assert_eq!(stardew::read_manual_path_from(&config_file), None);

        app.path_input = manual_path.clone();
        app.save_path();
        assert_eq!(app.path_source, PathSource::Manual);

        app.apply_detection_result(None);
        assert_eq!(app.path_source, PathSource::Manual);
        assert_eq!(app.path_input, manual_path);
        assert_eq!(app.notice, Some(SettingsNotice::AutoMissingKeptManual));
        assert_eq!(
            stardew::read_manual_path_from(&config_file).as_deref(),
            Some(manual_path.as_str())
        );
    }

    #[test]
    fn editing_the_path_field_and_clicking_save_persists_the_manual_path() {
        let temp = TempDir::new("settings-end-to-end");
        let auto_path = make_game_dir(&temp.0.join("auto"));
        let manual_path = make_game_dir(&temp.0.join("manual"));
        let config_file = temp.0.join("config").join("game_path.txt");

        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(Some(config_file.clone()), Some(auto_path), None);
        app.current = Page::Settings;
        run_frame(&ctx, &mut app, Vec::new(), 0.0);

        let input_rect = ctx
            .read_response(Id::unique(PATH_INPUT_ID))
            .expect("path field")
            .rect;
        click_at(&ctx, &mut app, input_rect.center(), 1.0);

        let key = |key, modifiers, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };

        // 在输入框中按方向键不应该切换页面。
        run_frame(
            &ctx,
            &mut app,
            vec![key(Key::ArrowDown, Modifiers::NONE, true)],
            2.10,
        );
        run_frame(
            &ctx,
            &mut app,
            vec![key(Key::ArrowDown, Modifiers::NONE, false)],
            2.15,
        );
        assert_eq!(app.current_page(), Page::Settings);

        let select_all = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        run_frame(&ctx, &mut app, vec![key(Key::A, select_all, true)], 2.2);
        run_frame(&ctx, &mut app, vec![key(Key::A, select_all, false)], 2.25);
        run_frame(&ctx, &mut app, vec![Event::Text(manual_path.clone())], 3.0);
        run_frame(&ctx, &mut app, Vec::new(), 3.1);
        assert_eq!(app.path_input, manual_path);

        let save_rect = ctx
            .read_response(Id::unique(SAVE_BUTTON_ID))
            .expect("save button")
            .rect;
        click_at(&ctx, &mut app, save_rect.center(), 4.0);
        let texts = run_frame(&ctx, &mut app, Vec::new(), 4.5);

        assert_eq!(app.path_source, PathSource::Manual);
        assert_eq!(app.applied_path.as_deref(), Some(manual_path.as_str()));
        assert_eq!(app.notice, Some(SettingsNotice::Saved));
        assert_eq!(
            stardew::read_manual_path_from(&config_file).as_deref(),
            Some(manual_path.as_str())
        );
        assert!(texts.iter().any(|text| text == "手动设置"));
        assert!(
            texts
                .iter()
                .any(|text| text == "手动路径已保存，已找到星露谷游戏目录。")
        );
    }

    #[test]
    fn pressing_enter_in_the_path_field_saves_the_manual_path() {
        let temp = TempDir::new("settings-enter");
        let auto_path = make_game_dir(&temp.0.join("auto"));
        let manual_path = make_game_dir(&temp.0.join("manual"));
        let config_file = temp.0.join("config").join("game_path.txt");

        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::from_paths(Some(config_file.clone()), Some(auto_path), None);
        app.current = Page::Settings;
        run_frame(&ctx, &mut app, Vec::new(), 0.0);

        let input_rect = ctx
            .read_response(Id::unique(PATH_INPUT_ID))
            .expect("path field")
            .rect;
        click_at(&ctx, &mut app, input_rect.center(), 1.0);

        let select_all = Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        };
        let key = |key, modifiers, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        run_frame(&ctx, &mut app, vec![key(Key::A, select_all, true)], 2.0);
        run_frame(&ctx, &mut app, vec![key(Key::A, select_all, false)], 2.05);
        run_frame(&ctx, &mut app, vec![Event::Text(manual_path.clone())], 2.5);
        run_frame(&ctx, &mut app, Vec::new(), 2.6);
        assert_eq!(app.path_input, manual_path);

        run_frame(
            &ctx,
            &mut app,
            vec![key(Key::Enter, Modifiers::NONE, true)],
            3.0,
        );
        run_frame(
            &ctx,
            &mut app,
            vec![key(Key::Enter, Modifiers::NONE, false)],
            3.05,
        );
        let texts = run_frame(&ctx, &mut app, Vec::new(), 3.5);

        assert_eq!(app.path_source, PathSource::Manual);
        assert_eq!(app.applied_path.as_deref(), Some(manual_path.as_str()));
        assert_eq!(app.notice, Some(SettingsNotice::Saved));
        assert_eq!(
            stardew::read_manual_path_from(&config_file).as_deref(),
            Some(manual_path.as_str())
        );
        assert!(texts.iter().any(|text| text == "手动设置"));
    }
}
