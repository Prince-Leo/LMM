use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Label, Layout, Margin,
    OpenUrl, Rect, RichText, ScrollArea, Sense, Shadow, Stroke, StrokeKind, TextEdit, TextWrapMode,
    Ui, UiBuilder, Vec2, pos2, vec2,
};
use serde::Deserialize;

use crate::{
    app::{ButtonKind, action_button, pill_badge, settings_card_frame},
    config, icons, theme,
};

const API_BASE: &str = "https://api.nexusmods.com/v1";
const STARDEW_DOMAIN: &str = "stardewvalley";
const KEY_FILE_NAME: &str = "nexus_api_key.txt";
const REFRESH_BUTTON_ID: &str = "browse_refresh_button";
const RETRY_BUTTON_ID: &str = "browse_retry_button";
const GO_SETTINGS_BUTTON_ID: &str = "browse_go_settings_button";
const NEXUS_INPUT_ID: &str = "nexus_api_key_input";
const NEXUS_SAVE_BUTTON_ID: &str = "nexus_api_key_save_button";
const NEXUS_CLEAR_BUTTON_ID: &str = "nexus_api_key_clear_button";

/// Nexus Mods 的 API Key 管理页面。
pub const NEXUS_API_KEY_URL: &str = "https://www.nexusmods.com/users/myaccount?tab=api+access";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModFeed {
    LatestAdded,
    LatestUpdated,
    Trending,
}

impl ModFeed {
    pub const ALL: [Self; 3] = [Self::LatestAdded, Self::LatestUpdated, Self::Trending];

    pub const fn label(self) -> &'static str {
        match self {
            Self::LatestAdded => "最新发布",
            Self::LatestUpdated => "最近更新",
            Self::Trending => "热门趋势",
        }
    }

    fn endpoint(self) -> &'static str {
        match self {
            Self::LatestAdded => "latest_added.json",
            Self::LatestUpdated => "latest_updated.json",
            Self::Trending => "trending.json",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct NexusAccount {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NexusMod {
    #[serde(default)]
    pub mod_id: u64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub endorsement_count: u64,
    #[serde(default)]
    pub mod_downloads: u64,
    #[serde(default)]
    pub updated_time: Option<String>,
    #[serde(default)]
    pub created_time: Option<String>,
    #[serde(default)]
    pub contains_adult_content: bool,
}

impl NexusMod {
    fn display_name(&self) -> String {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("模组 #{}", self.mod_id))
    }

    fn url(&self) -> String {
        format!(
            "https://www.nexusmods.com/{STARDEW_DOMAIN}/mods/{}",
            self.mod_id
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    message: String,
    authentication: bool,
}

#[derive(Debug)]
enum BrowseResult {
    ModsFetched {
        feed: ModFeed,
        mods: Vec<NexusMod>,
    },
    ModsFailed {
        message: String,
        authentication: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowseLoading {
    Fetching,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BrowseError {
    message: String,
    authentication: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrowseAction {
    None,
    OpenSettings,
    Refresh,
    Retry,
    SelectFeed(ModFeed),
}

pub struct BrowseState {
    key: Option<String>,
    feed: ModFeed,
    mods: Vec<NexusMod>,
    loaded_feed: Option<ModFeed>,
    loading: Option<BrowseLoading>,
    error: Option<BrowseError>,
    task: Option<Receiver<BrowseResult>>,
}

impl Default for BrowseState {
    fn default() -> Self {
        Self {
            key: None,
            feed: ModFeed::LatestAdded,
            mods: Vec::new(),
            loaded_feed: None,
            loading: None,
            error: None,
            task: None,
        }
    }
}

impl BrowseState {
    /// 显示游览页。返回 `true` 表示用户点击了“前往设置”。
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, available_key: Option<&str>) -> bool {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.update_key(available_key);
        self.maybe_auto_fetch();
        self.paint_background(ui, rect);

        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 24.0 } else { 40.0 };
        let top_padding = if compact { 24.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0).clamp(360.0, 900.0);
        let container = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top() + top_padding),
            vec2(width, rect.height() - top_padding - 18.0),
        );
        let mut action = BrowseAction::None;

        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(container)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(width);
                ui.label(
                    RichText::new("游览")
                        .font(theme::bold(30.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("发现星露谷的模组，由 Nexus Mods 提供数据。")
                        .font(theme::regular(14.0))
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(if compact { 16.0 } else { 22.0 });

                if self.key.is_none() {
                    let card_width = width.min(620.0);
                    let top = ui.cursor().top();
                    let card_rect = Rect::from_min_size(
                        pos2(rect.center().x - card_width / 2.0, top),
                        vec2(card_width, rect.bottom() - top),
                    );
                    let _ = ui.scope_builder(
                        UiBuilder::new()
                            .max_rect(card_rect)
                            .layout(Layout::top_down(Align::LEFT)),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            key_required_card(ui, &mut action, compact);
                        },
                    );
                } else {
                    self.mod_browser(ui, compact, &mut action);
                }
            },
        );

        self.handle_action(action)
    }

    fn update_key(&mut self, available_key: Option<&str>) {
        let normalized = available_key.map(clean_key).filter(|key| !key.is_empty());
        if normalized.as_deref() == self.key.as_deref() {
            return;
        }
        self.key = normalized;
        self.mods.clear();
        self.loaded_feed = None;
        self.loading = None;
        self.error = None;
        self.task = None;
    }

    fn paint_background(&self, ui: &Ui, rect: Rect) {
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

    fn mod_browser(&mut self, ui: &mut Ui, compact: bool, action: &mut BrowseAction) {
        let busy = self.task.is_some();
        let tabs_height = 36.0;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), tabs_height),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for feed in ModFeed::ALL {
                    if feed_tab(
                        ui,
                        Id::unique(("browse_feed", feed.endpoint())),
                        feed.label(),
                        self.feed == feed,
                        !busy,
                    ) {
                        *action = BrowseAction::SelectFeed(feed);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(
                        ui,
                        Id::unique(REFRESH_BUTTON_ID),
                        "刷新",
                        !busy && self.key.is_some(),
                    ) {
                        *action = BrowseAction::Refresh;
                    }
                });
            },
        );

        ui.add_space(10.0);
        if self.loading == Some(BrowseLoading::Fetching) {
            status_line(ui, "正在从 Nexus Mods 加载模组…", theme::ACCENT);
        } else if let Some(loaded_feed) = self.loaded_feed {
            status_line(
                ui,
                &format!(
                    "已连接 Nexus Mods · {} 共 {} 个模组",
                    loaded_feed.label(),
                    self.mods.len()
                ),
                theme::TEXT_SECONDARY,
            );
        }
        ui.add_space(12.0);

        if self.loading == Some(BrowseLoading::Fetching) && self.loaded_feed != Some(self.feed) {
            loading_card(ui, compact);
            return;
        }
        if let Some(error) = &self.error {
            error_card(ui, &error.message, error.authentication, action, compact);
            return;
        }
        if self.loaded_feed != Some(self.feed) {
            return;
        }
        if self.mods.is_empty() {
            empty_card(ui, "这个列表暂时没有可显示的模组。");
            return;
        }

        let scroll_height = ui.available_height().max(120.0);
        let _ = ScrollArea::vertical()
            .id_salt("browse_mods_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(ui.available_width());
                for (index, module) in self.mods.iter().enumerate() {
                    mod_card(ui, index, module, compact);
                    ui.add_space(10.0);
                }
                ui.add_space(4.0);
            });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(task) = self.task.as_ref() else {
            return;
        };
        match task.try_recv() {
            Ok(result) => {
                self.task = None;
                self.handle_result(result);
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            Err(TryRecvError::Disconnected) => {
                self.task = None;
                self.loading = None;
                self.error = Some(BrowseError {
                    message: "Nexus Mods 请求意外中断，请重试。".to_owned(),
                    authentication: false,
                });
            }
        }
    }

    fn maybe_auto_fetch(&mut self) {
        if self.key.is_some()
            && self.task.is_none()
            && self.loading.is_none()
            && self.error.is_none()
            && self.loaded_feed != Some(self.feed)
        {
            let feed = self.feed;
            self.start_fetch(feed);
        }
    }

    fn start_fetch(&mut self, feed: ModFeed) {
        if self.task.is_some() {
            return;
        }
        let Some(key) = self.key.clone() else {
            return;
        };
        self.error = None;
        self.loading = Some(BrowseLoading::Fetching);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = match fetch_mods(feed, &key) {
                Ok(mods) => BrowseResult::ModsFetched { feed, mods },
                Err(failure) => BrowseResult::ModsFailed {
                    message: failure.message,
                    authentication: failure.authentication,
                },
            };
            let _ = sender.send(result);
        });
        self.task = Some(receiver);
    }

    fn handle_result(&mut self, result: BrowseResult) {
        match result {
            BrowseResult::ModsFetched { feed, mods } => {
                self.loading = None;
                self.mods = mods;
                self.loaded_feed = Some(feed);
                self.error = None;
            }
            BrowseResult::ModsFailed {
                message,
                authentication,
            } => {
                self.loading = None;
                self.error = Some(BrowseError {
                    message,
                    authentication,
                });
            }
        }
    }

    fn handle_action(&mut self, action: BrowseAction) -> bool {
        match action {
            BrowseAction::OpenSettings => return true,
            BrowseAction::Refresh => {
                let feed = self.feed;
                self.start_fetch(feed);
            }
            BrowseAction::Retry => {
                let feed = self.feed;
                self.start_fetch(feed);
            }
            BrowseAction::SelectFeed(feed) => {
                if self.task.is_some() {
                    return false;
                }
                self.feed = feed;
                self.error = None;
                self.start_fetch(feed);
            }
            BrowseAction::None => {}
        }
        false
    }
}

#[derive(Debug)]
enum KeyValidationResult {
    Valid { key: String },
    Invalid { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NexusKeyAction {
    None,
    Save,
    Clear,
}

/// 设置页中的 Nexus Mods API Key 配置卡片。
#[derive(Default)]
pub struct NexusKeySettings {
    saved: Option<String>,
    input: String,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    task: Option<Receiver<KeyValidationResult>>,
}

impl NexusKeySettings {
    pub fn load_from_disk() -> Self {
        Self {
            saved: load_saved_key(),
            ..Self::default()
        }
    }

    pub fn saved_key(&self) -> Option<&str> {
        self.saved.as_deref()
    }

    pub fn show(&mut self, ui: &mut Ui, compact: bool) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);

        let has_saved_key = self.saved.is_some();
        let loading = self.loading;
        let input_id = Id::unique(NEXUS_INPUT_ID);
        let focused = ui.memory(|memory| memory.has_focus(input_id));
        let badge = if has_saved_key {
            (
                "已配置",
                theme::SUCCESS,
                Color32::from_rgb(232, 247, 241),
                Color32::from_rgb(34, 166, 123),
            )
        } else {
            (
                "未配置",
                Color32::from_rgb(166, 98, 18),
                Color32::from_rgb(255, 243, 224),
                Color32::from_rgb(221, 152, 58),
            )
        };
        let caption = if loading {
            "正在验证 API Key，请稍候…"
        } else if has_saved_key {
            "已配置，可在游览页浏览星露谷模组。"
        } else {
            "未配置，请在这里填写后才能在游览页加载模组。"
        };
        let mut action = NexusKeyAction::None;

        settings_card_frame(compact).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(
                    icon_rect,
                    CornerRadius::same(12),
                    Color32::from_rgb(240, 238, 255),
                );
                icons::paint_sparkle(painter, icon_rect.center(), 11.0, theme::ACCENT);
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.add_space(1.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Nexus Mods API Key")
                                .font(theme::bold(18.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        let (label, foreground, background, dot) = badge;
                        pill_badge(ui, label, foreground, background, dot);
                    });
                    ui.add_space(2.0);
                    ui.add(
                        Label::new(
                            RichText::new(caption)
                                .font(theme::regular(12.5))
                                .color(if loading {
                                    theme::ACCENT
                                } else {
                                    theme::TEXT_SECONDARY
                                }),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                });
            });

            ui.add_space(if compact { 12.0 } else { 14.0 });
            Frame::new()
                .fill(if focused {
                    theme::CARD_BG
                } else {
                    theme::FIELD_BG
                })
                .stroke(Stroke::new(
                    if focused { 1.5 } else { 1.0 },
                    if focused {
                        theme::ACCENT
                    } else {
                        theme::FIELD_BORDER
                    },
                ))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let response = ui.add(
                        TextEdit::singleline(&mut self.input)
                            .id(input_id)
                            .password(true)
                            .frame(Frame::NONE)
                            .font(theme::regular(15.0))
                            .text_color(theme::TEXT_PRIMARY)
                            .hint_text(
                                RichText::new("粘贴 Nexus Mods API Key")
                                    .font(theme::regular(15.0))
                                    .color(theme::TEXT_MUTED),
                            )
                            .margin(Margin::ZERO)
                            .desired_width(f32::INFINITY)
                            .align(Align2::LEFT_CENTER)
                            .char_limit(512),
                    );
                    if response.changed() {
                        self.error = None;
                        self.notice = None;
                    }
                    let enter_pressed = ui.input(|input| input.key_pressed(Key::Enter));
                    if enter_pressed
                        && (response.has_focus() || response.lost_focus())
                        && !clean_key(&self.input).is_empty()
                        && !self.loading
                        && self.task.is_none()
                    {
                        action = NexusKeyAction::Save;
                    }
                });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if link_label(ui, "获取 Nexus API Key ↗", theme::ACCENT) {
                    ui.ctx().open_url(OpenUrl::new_tab(NEXUS_API_KEY_URL));
                }
                ui.add(
                    Label::new(
                        RichText::new(
                            "密钥保存在 文档\\LMManager\\nexus_api_key.txt，仅用于访问 Nexus Mods API。",
                        )
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_MUTED),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
            });

            if let Some(error) = &self.error {
                ui.add_space(8.0);
                status_line(ui, error, theme::DANGER);
            }
            if let Some(notice) = &self.notice {
                ui.add_space(8.0);
                status_line(ui, notice, theme::SUCCESS);
            }

            ui.add_space(if compact { 12.0 } else { 14.0 });
            let save_enabled =
                !clean_key(&self.input).is_empty() && !loading && self.task.is_none();
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 42.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if action_button(
                        ui,
                        Id::unique(NEXUS_SAVE_BUTTON_ID),
                        "保存并验证",
                        ButtonKind::Primary,
                        save_enabled,
                    ) {
                        action = NexusKeyAction::Save;
                    }
                    if has_saved_key
                        && action_button(
                            ui,
                            Id::unique(NEXUS_CLEAR_BUTTON_ID),
                            "清除 Key",
                            ButtonKind::Secondary,
                            !loading && self.task.is_none(),
                        )
                    {
                        action = NexusKeyAction::Clear;
                    }
                },
            );
        });

        match action {
            NexusKeyAction::Save => self.start_validate(),
            NexusKeyAction::Clear => self.clear_key(),
            NexusKeyAction::None => {}
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(task) = self.task.as_ref() else {
            return;
        };
        match task.try_recv() {
            Ok(result) => {
                self.task = None;
                self.loading = false;
                match result {
                    KeyValidationResult::Valid { key } => match save_api_key(&key) {
                        Ok(()) => {
                            self.saved = Some(key);
                            self.input.clear();
                            self.error = None;
                            self.notice = Some("API Key 已验证并保存到 LMManager。".to_owned());
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.notice = None;
                        }
                    },
                    KeyValidationResult::Invalid { message } => {
                        self.error = Some(message);
                        self.notice = None;
                    }
                }
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            Err(TryRecvError::Disconnected) => {
                self.task = None;
                self.loading = false;
                self.error = Some("API Key 验证请求意外中断，请重试。".to_owned());
                self.notice = None;
            }
        }
    }

    fn start_validate(&mut self) {
        if self.loading || self.task.is_some() {
            return;
        }
        let key = clean_key(&self.input);
        if key.is_empty() {
            return;
        }
        self.error = None;
        self.notice = None;
        self.loading = true;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = match validate_api_key(&key) {
                Ok(_) => KeyValidationResult::Valid { key },
                Err(failure) => KeyValidationResult::Invalid {
                    message: failure.message,
                },
            };
            let _ = sender.send(result);
        });
        self.task = Some(receiver);
    }

    fn clear_key(&mut self) {
        if self.loading || self.task.is_some() {
            return;
        }
        match clear_saved_key() {
            Ok(()) => {
                self.saved = None;
                self.input.clear();
                self.error = None;
                self.notice = Some("已清除 API Key。".to_owned());
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
    }
}

fn clean_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    unquoted.trim().to_owned()
}

fn key_file_path() -> Option<PathBuf> {
    config::manager_file(KEY_FILE_NAME)
}

fn load_saved_key() -> Option<String> {
    key_file_path().and_then(|path| read_key_from(&path))
}

fn read_key_from(path: &Path) -> Option<String> {
    let key = clean_key(&fs::read_to_string(path).ok()?);
    (!key.is_empty()).then_some(key)
}

fn save_api_key(key: &str) -> Result<(), String> {
    let path = key_file_path().ok_or_else(|| "无法定位当前用户的配置目录。".to_owned())?;
    write_key_to(&path, key)
}

fn write_key_to(path: &Path, key: &str) -> Result<(), String> {
    let key = clean_key(key);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("无法创建配置目录：{error}"))?;
    }
    fs::write(path, format!("{key}\n")).map_err(|error| format!("无法保存 API Key：{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("无法设置 API Key 文件权限：{error}"))?;
    }
    Ok(())
}

fn clear_saved_key() -> Result<(), String> {
    let Some(path) = key_file_path() else {
        return Ok(());
    };
    clear_key_at(&path)
}

fn clear_key_at(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("无法清除 API Key：{error}")),
    }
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
        .user_agent("LMM/0.1.0 (Stardew Valley mod manager)")
        .build()
        .into()
}

fn classify_api_error(error: ureq::Error) -> Failure {
    match error {
        ureq::Error::StatusCode(401) => Failure {
            message: "Nexus API Key 无效或已过期（HTTP 401），请重新设置 API Key。".to_owned(),
            authentication: true,
        },
        ureq::Error::StatusCode(403) => Failure {
            message: "Nexus Mods 拒绝访问（HTTP 403），请检查 API Key 权限。".to_owned(),
            authentication: true,
        },
        ureq::Error::StatusCode(429) => Failure {
            message: "Nexus Mods 请求过于频繁（HTTP 429），请稍后再试。".to_owned(),
            authentication: false,
        },
        ureq::Error::StatusCode(code) => Failure {
            message: format!("Nexus Mods 返回错误（HTTP {code}）。"),
            authentication: false,
        },
        other => Failure {
            message: format!("无法连接 Nexus Mods：{other}"),
            authentication: false,
        },
    }
}

fn validate_api_key(key: &str) -> Result<NexusAccount, Failure> {
    let mut response = http_agent()
        .get(&format!("{API_BASE}/users/validate.json"))
        .header("apikey", key)
        .header("Accept", "application/json")
        .call()
        .map_err(classify_api_error)?;
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| Failure {
            message: format!("读取 Nexus Mods 验证结果失败：{error}"),
            authentication: false,
        })?;
    parse_account_json(&body).map_err(|message| Failure {
        message,
        authentication: false,
    })
}

fn fetch_mods(feed: ModFeed, key: &str) -> Result<Vec<NexusMod>, Failure> {
    let url = format!("{API_BASE}/games/{STARDEW_DOMAIN}/mods/{}", feed.endpoint());
    let mut response = http_agent()
        .get(&url)
        .header("apikey", key)
        .header("Accept", "application/json")
        .call()
        .map_err(classify_api_error)?;
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| Failure {
            message: format!("读取 Nexus Mods 模组列表失败：{error}"),
            authentication: false,
        })?;
    parse_mods_json(&body).map_err(|message| Failure {
        message,
        authentication: false,
    })
}

fn parse_account_json(body: &str) -> Result<NexusAccount, String> {
    serde_json::from_str(body).map_err(|error| format!("解析 Nexus Mods 验证结果失败：{error}"))
}

fn parse_mods_json(body: &str) -> Result<Vec<NexusMod>, String> {
    serde_json::from_str(body).map_err(|error| format!("解析 Nexus Mods 模组列表失败：{error}"))
}

fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            output.push(',');
        }
        output.push(character);
    }
    output
}

fn short_date(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    let date = value.split('T').next().unwrap_or(value).trim();
    (!date.is_empty()).then(|| date.to_owned())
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

fn link_label(ui: &mut Ui, text: &str, color: Color32) -> bool {
    ui.add(
        Label::new(
            RichText::new(text)
                .font(theme::regular(13.0))
                .color(color)
                .underline(),
        )
        .sense(Sense::click()),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}

fn feed_tab(ui: &mut Ui, id: Id, label: &str, selected: bool, enabled: bool) -> bool {
    let font = if selected {
        theme::bold(13.5)
    } else {
        theme::regular(13.5)
    };
    let text_color = if selected {
        Color32::WHITE
    } else if enabled {
        theme::TEXT_SECONDARY
    } else {
        theme::TEXT_MUTED
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), text_color);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 30.0, 36.0), Sense::hover());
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
    let keyboard = enabled
        && response.has_focus()
        && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space));
    let clicked = enabled && (response.clicked() || keyboard);
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        enabled && response.hovered() && !selected,
        0.10,
    );
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    let fill = if selected {
        if pressed {
            theme::ACCENT_DEEP
        } else {
            theme::ACCENT
        }
    } else {
        theme::mix(Color32::WHITE, Color32::from_rgb(241, 243, 251), hover)
    };
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    if !selected {
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(
                1.0,
                theme::mix(theme::FIELD_BORDER, Color32::from_rgb(202, 208, 226), hover),
            ),
            StrokeKind::Inside,
        );
    }
    painter.galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text_color,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(12),
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(132, 117, 250, 180)),
            StrokeKind::Outside,
        );
    }
    clicked
}

fn small_button(ui: &mut Ui, id: Id, label: &str, enabled: bool) -> bool {
    let font = theme::regular(13.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::BLACK);
    let (rect, _) = ui.allocate_exact_size(
        vec2((galley.size().x + 26.0).max(48.0), 34.0),
        Sense::hover(),
    );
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
    let keyboard = enabled
        && response.has_focus()
        && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space));
    let clicked = enabled && (response.clicked() || keyboard);
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        enabled && response.hovered(),
        0.10,
    );
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    let fill = if pressed {
        Color32::from_rgb(232, 235, 247)
    } else {
        theme::mix(
            Color32::from_rgb(248, 249, 252),
            Color32::from_rgb(240, 242, 250),
            hover,
        )
    };
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(
            1.0,
            theme::mix(theme::FIELD_BORDER, Color32::from_rgb(198, 205, 224), hover),
        ),
        StrokeKind::Inside,
    );
    let text_color = if enabled {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_MUTED
    };
    painter.galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text_color,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(12),
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(132, 117, 250, 180)),
            StrokeKind::Outside,
        );
    }
    clicked
}

fn state_card_frame() -> Frame {
    Frame::new()
        .fill(theme::CARD_BG)
        .stroke(Stroke::new(1.0, theme::CARD_BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(26))
        .shadow(Shadow {
            offset: [0, 16],
            blur: 40,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(50, 58, 104, 20),
        })
}

fn key_required_card(ui: &mut Ui, action: &mut BrowseAction, compact: bool) {
    state_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(if compact { 6.0 } else { 12.0 });
        ui.vertical_centered(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                icon_rect,
                CornerRadius::same(14),
                Color32::from_rgb(240, 238, 255),
            );
            icons::paint_sparkle(painter, icon_rect.center(), 12.5, theme::ACCENT);
            ui.add_space(14.0);
            ui.label(
                RichText::new("尚未配置 Nexus API Key")
                    .font(theme::bold(20.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(8.0);
            ui.add(
                Label::new(
                    RichText::new("请先前往“设置”页配置 Nexus API Key，然后再回来浏览星露谷模组。")
                        .font(theme::regular(14.0))
                        .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(18.0);
            ui.allocate_ui_with_layout(
                vec2(120.0, 42.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if action_button(
                        ui,
                        Id::unique(GO_SETTINGS_BUTTON_ID),
                        "前往设置",
                        ButtonKind::Primary,
                        true,
                    ) {
                        *action = BrowseAction::OpenSettings;
                    }
                },
            );
        });
        ui.add_space(if compact { 10.0 } else { 16.0 });
    });
}

fn loading_card(ui: &mut Ui, compact: bool) {
    state_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                icon_rect,
                CornerRadius::same(14),
                Color32::from_rgb(240, 238, 255),
            );
            icons::paint_sparkle(painter, icon_rect.center(), 12.0, theme::ACCENT);
            ui.add_space(12.0);
            ui.label(
                RichText::new("正在加载星露谷模组")
                    .font(theme::bold(18.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("正在从 Nexus Mods 获取列表，请稍候…")
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_SECONDARY),
            );
        });
        ui.add_space(if compact { 12.0 } else { 18.0 });
    });
}

fn empty_card(ui: &mut Ui, message: &str) {
    state_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(message)
                    .font(theme::regular(14.0))
                    .color(theme::TEXT_SECONDARY),
            );
        });
        ui.add_space(10.0);
    });
}

fn error_card(
    ui: &mut Ui,
    message: &str,
    authentication: bool,
    action: &mut BrowseAction,
    compact: bool,
) {
    state_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(4.0);
        ui.label(
            RichText::new("无法加载模组列表")
                .font(theme::bold(17.0))
                .color(theme::DANGER),
        );
        ui.add_space(7.0);
        ui.add(
            Label::new(
                RichText::new(message)
                    .font(theme::regular(13.5))
                    .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
        ui.add_space(if compact { 14.0 } else { 18.0 });
        let (primary_label, primary_action, primary_id) = if authentication {
            (
                "前往设置",
                BrowseAction::OpenSettings,
                GO_SETTINGS_BUTTON_ID,
            )
        } else {
            ("重试", BrowseAction::Retry, RETRY_BUTTON_ID)
        };
        let (secondary_label, secondary_action, secondary_id) = if authentication {
            ("重试", BrowseAction::Retry, RETRY_BUTTON_ID)
        } else {
            (
                "前往设置",
                BrowseAction::OpenSettings,
                GO_SETTINGS_BUTTON_ID,
            )
        };
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 42.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if action_button(
                    ui,
                    Id::unique(primary_id),
                    primary_label,
                    ButtonKind::Primary,
                    true,
                ) {
                    *action = primary_action;
                }
                if action_button(
                    ui,
                    Id::unique(secondary_id),
                    secondary_label,
                    ButtonKind::Secondary,
                    true,
                ) {
                    *action = secondary_action;
                }
            },
        );
    });
}

fn mod_card(ui: &mut Ui, index: usize, module: &NexusMod, compact: bool) {
    Frame::new()
        .fill(theme::CARD_BG)
        .stroke(Stroke::new(1.0, theme::CARD_BORDER))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(
            if compact { 16 } else { 20 },
            if compact { 14 } else { 16 },
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (index_rect, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(
                    index_rect,
                    CornerRadius::same(12),
                    Color32::from_rgb(241, 239, 255),
                );
                painter.text(
                    index_rect.center(),
                    Align2::CENTER_CENTER,
                    format!("{:02}", index + 1),
                    theme::bold(14.0),
                    theme::ACCENT,
                );
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.add(
                        Label::new(
                            RichText::new(module.display_name())
                                .font(theme::bold(17.0))
                                .color(theme::TEXT_PRIMARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                    ui.add_space(3.0);

                    let mut meta = Vec::new();
                    if let Some(author) = module
                        .author
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                    {
                        meta.push(format!("作者 {author}"));
                    }
                    if let Some(version) = module
                        .version
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                    {
                        meta.push(format!("版本 {version}"));
                    }
                    if let Some(date) = short_date(
                        module
                            .updated_time
                            .as_deref()
                            .or(module.created_time.as_deref()),
                    ) {
                        meta.push(format!("更新于 {date}"));
                    }
                    if module.contains_adult_content {
                        meta.push("含成人内容".to_owned());
                    }
                    if !meta.is_empty() {
                        ui.add(
                            Label::new(
                                RichText::new(meta.join("  ·  "))
                                    .font(theme::regular(12.5))
                                    .color(theme::TEXT_MUTED),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    }

                    if let Some(summary) = module
                        .summary
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                    {
                        ui.add_space(6.0);
                        ui.add(
                            Label::new(
                                RichText::new(summary)
                                    .font(theme::regular(13.0))
                                    .color(theme::TEXT_SECONDARY),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    }

                    ui.add_space(9.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "推荐 {}",
                                format_count(module.endorsement_count)
                            ))
                            .font(theme::regular(12.5))
                            .color(theme::TEXT_SECONDARY),
                        );
                        ui.label(
                            RichText::new(format!("下载 {}", format_count(module.mod_downloads)))
                                .font(theme::regular(12.5))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if link_label(ui, "在 Nexus 查看 ↗", theme::ACCENT) {
                                ui.ctx().open_url(OpenUrl::new_tab(module.url()));
                            }
                        });
                    });
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use std::{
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
                "lmm-browse-test-{}-{label}-{nonce}-{}",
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

    fn sample_mods_json() -> &'static str {
        r#"[
            {
                "mod_id": 1348,
                "name": "Content Patcher",
                "summary": "Loads content packs that change the game's data, images, and maps without replacing game files.",
                "version": "2.7.0",
                "author": "Pathoschild",
                "endorsement_count": 123456,
                "mod_downloads": 9876543,
                "contains_adult_content": false,
                "updated_time": "2026-12-27T08:30:00.000+00:00",
                "created_time": "2018-02-14T00:00:00.000+00:00"
            },
            {
                "mod_id": 1915,
                "name": "Stardew Valley Expanded",
                "summary": "An expansion mod for Stardew Valley.",
                "version": "1.15.11",
                "author": "FlashShifter",
                "endorsement_count": 42000,
                "mod_downloads": 1234567,
                "contains_adult_content": false,
                "updated_time": "2026-12-20T10:00:00.000+00:00"
            }
        ]"#
    }

    fn run_browse_frame(
        ctx: &egui::Context,
        state: &mut BrowseState,
        key: Option<&str>,
    ) -> (Vec<String>, bool) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 720.0))),
            events: Vec::<Event>::new(),
            ..Default::default()
        };
        let mut open_settings = false;
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    open_settings = state.show(ui, ui.max_rect(), key);
                });
        });
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        (texts, open_settings)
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
    fn feed_definitions_match_nexus_v1_endpoints() {
        assert_eq!(ModFeed::LatestAdded.endpoint(), "latest_added.json");
        assert_eq!(ModFeed::LatestUpdated.endpoint(), "latest_updated.json");
        assert_eq!(ModFeed::Trending.endpoint(), "trending.json");
        assert_eq!(
            ModFeed::ALL.map(ModFeed::label),
            ["最新发布", "最近更新", "热门趋势"]
        );
    }

    #[test]
    fn api_key_is_sanitized_and_round_trips_through_local_config() {
        assert_eq!(clean_key("  \"abc123\" \r\n"), "abc123");
        let temp = TempDir::new("key");
        let path = temp.0.join("LMM").join(KEY_FILE_NAME);
        assert_eq!(read_key_from(&path), None);

        write_key_to(&path, "  'secret-key'  ").expect("save key");
        assert_eq!(read_key_from(&path).as_deref(), Some("secret-key"));
        clear_key_at(&path).expect("clear key");
        assert_eq!(read_key_from(&path), None);
        clear_key_at(&path).expect("clearing an absent key is fine");
    }

    #[test]
    fn mods_json_parsing_handles_optional_fields() {
        let mods: Vec<NexusMod> = serde_json::from_str(sample_mods_json()).expect("parse mods");
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[0].display_name(), "Content Patcher");
        assert_eq!(mods[0].mod_id, 1348);
        assert_eq!(
            mods[0].url(),
            "https://www.nexusmods.com/stardewvalley/mods/1348"
        );
        assert_eq!(
            short_date(mods[0].updated_time.as_deref()).as_deref(),
            Some("2026-12-27")
        );

        let minimal: Vec<NexusMod> =
            serde_json::from_str(r#"[{ "mod_id": 7 }]"#).expect("parse minimal mod");
        assert_eq!(minimal[0].display_name(), "模组 #7");
        assert_eq!(minimal[0].mod_downloads, 0);
    }

    #[test]
    fn account_validation_json_parses_user_name() {
        let account = parse_account_json(
            r#"{ "user_id": 1, "name": "TestUser", "is_premium": true, "profile_url": "https://example.com" }"#,
        )
        .expect("parse account");
        assert_eq!(account.name.as_deref(), Some("TestUser"));
    }

    #[test]
    fn counts_and_dates_are_formatted_for_the_ui() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1234), "1,234");
        assert_eq!(format_count(9876543), "9,876,543");
        assert_eq!(
            short_date(Some("2026-12-27T08:30:00Z")).as_deref(),
            Some("2026-12-27")
        );
        assert_eq!(short_date(None), None);
    }

    #[test]
    fn missing_key_reminds_user_to_open_settings() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut state = BrowseState::default();
        let (texts, open_settings) = run_browse_frame(&ctx, &mut state, None);
        for expected in [
            "游览",
            "尚未配置 Nexus API Key",
            "请先前往“设置”页配置 Nexus API Key，然后再回来浏览星露谷模组。",
            "前往设置",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(!open_settings);
        assert!(!texts.iter().any(|text| text == "保存并加载"));
        assert!(!texts.iter().any(|text| text == "Nexus API Key"));
        assert!(
            ctx.read_response(Id::unique(GO_SETTINGS_BUTTON_ID))
                .is_some()
        );
        assert!(state.handle_action(BrowseAction::OpenSettings));
    }

    #[test]
    fn cached_mod_feed_renders_mod_cards_without_network() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mods: Vec<NexusMod> = serde_json::from_str(sample_mods_json()).expect("parse mods");
        let mut state = BrowseState {
            key: Some("test-key".to_owned()),
            feed: ModFeed::LatestAdded,
            mods,
            loaded_feed: Some(ModFeed::LatestAdded),
            loading: None,
            error: None,
            task: None,
        };
        let (texts, open_settings) = run_browse_frame(&ctx, &mut state, Some("test-key"));
        for expected in [
            "Content Patcher",
            "Stardew Valley Expanded",
            "作者 Pathoschild",
            "版本 2.7.0",
            "更新于 2026-12-27",
            "推荐 123,456",
            "下载 9,876,543",
            "在 Nexus 查看 ↗",
            "最新发布",
            "刷新",
            "已连接 Nexus Mods · 最新发布 共 2 个模组",
        ] {
            assert!(
                texts
                    .iter()
                    .any(|text| text == expected || text.contains(expected)),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(!open_settings);
        assert!(!texts.iter().any(|text| text == "Key 设置"));
        assert!(ctx.read_response(Id::unique(REFRESH_BUTTON_ID)).is_some());
    }

    #[test]
    fn settings_key_card_shows_saved_state_and_controls() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut settings = NexusKeySettings {
            saved: Some("saved-test-key".to_owned()),
            ..NexusKeySettings::default()
        };
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 720.0))),
            events: Vec::<Event>::new(),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    settings.show(ui, false);
                });
        });
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        for expected in [
            "Nexus Mods API Key",
            "已配置",
            "已配置，可在游览页浏览星露谷模组。",
            "保存并验证",
            "清除 Key",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(texts.iter().any(|text| text.contains("LMManager")));
        assert!(ctx.read_response(Id::unique(NEXUS_INPUT_ID)).is_some());
        assert!(
            ctx.read_response(Id::unique(NEXUS_SAVE_BUTTON_ID))
                .is_some()
        );
        assert!(
            ctx.read_response(Id::unique(NEXUS_CLEAR_BUTTON_ID))
                .is_some()
        );
    }

    #[test]
    #[ignore = "requires network access and uses an invalid test key"]
    fn live_invalid_key_is_reported_as_authentication_failure() {
        let failure = fetch_mods(ModFeed::LatestAdded, "invalid-test-key")
            .expect_err("invalid key must be rejected");
        assert!(failure.authentication);
        assert!(failure.message.contains("401"));
        assert!(failure.message.contains("API Key"));
    }
}
