use std::{
    collections::{HashMap, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, ComboBox, CornerRadius, CursorIcon, FontId, Frame,
    Id, Key, Label, Layout, Margin, OpenUrl, Pos2, Rect, RichText, ScrollArea, Sense, Shadow,
    Stroke, StrokeKind, TextEdit, TextWrapMode, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2,
    pos2, vec2,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    app::{ButtonKind, action_button, pill_badge, settings_card_frame},
    config, icons, theme,
};

const API_BASE: &str = "https://api.nexusmods.com/v1";
const GRAPHQL_URL: &str = "https://api.nexusmods.com/v2/graphql";
const STARDEW_DOMAIN: &str = "stardewvalley";
const STARDEW_GAME_ID: u64 = 1303;
const KEY_FILE_NAME: &str = "nexus_api_key.txt";
const PAGE_SIZE: usize = 15;
const SEARCH_CHAR_LIMIT: usize = 160;
const COVER_CACHE_CAPACITY: usize = 48;
const MAX_ACTIVE_COVERS: usize = 4;
const MAX_COVER_BYTES: u64 = 6 * 1024 * 1024;
const COVER_ASPECT: f32 = 16.0 / 9.0;
const GRID_GAP: f32 = 16.0;
const TOOLBAR_CONTROL_HEIGHT: f32 = 34.0;
const TOOLBAR_FONT_SIZE: f32 = 13.5;
const CARD_FOOTER_HEIGHT: f32 = 24.0;
const CARD_FOOTER_GAP: f32 = 6.0;
const CARD_FOOTER_FONT_SIZE: f32 = 11.5;
const MODS_QUERY: &str = r#"
query BrowseMods($filter: ModsFilter, $sort: [ModsSort!], $offset: Int, $count: Int) {
  mods(filter: $filter, sort: $sort, offset: $offset, count: $count) {
    totalCount
    nodes {
      modId
      name
      summary
      version
      author
      category
      endorsements
      downloads
      createdAt
      updatedAt
      adultContent
      pictureUrl
      thumbnailUrl
      thumbnailLargeUrl
      uploader { name }
    }
  }
}
"#;
const UPDATE_RESPONSE_LIMIT: u64 = 4 * 1024 * 1024;
const REFRESH_BUTTON_ID: &str = "browse_refresh_button";
const RETRY_BUTTON_ID: &str = "browse_retry_button";
const GO_SETTINGS_BUTTON_ID: &str = "browse_go_settings_button";
const SEARCH_INPUT_ID: &str = "browse_search_input";
const SEARCH_BUTTON_ID: &str = "browse_search_button";
const RESET_FILTERS_BUTTON_ID: &str = "browse_reset_filters_button";
const PREV_PAGE_BUTTON_ID: &str = "browse_prev_page_button";
const NEXT_PAGE_BUTTON_ID: &str = "browse_next_page_button";
const NEXUS_INPUT_ID: &str = "nexus_api_key_input";
const NEXUS_SAVE_BUTTON_ID: &str = "nexus_api_key_save_button";
const NEXUS_CLEAR_BUTTON_ID: &str = "nexus_api_key_clear_button";

/// Nexus Mods 的 API Key 管理页面。
pub const NEXUS_API_KEY_URL: &str = "https://www.nexusmods.com/users/myaccount?tab=api+access";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ModSort {
    Relevance,
    Newest,
    #[default]
    Downloads,
    Endorsements,
    Updated,
    Name,
}

impl ModSort {
    pub const ALL: [Self; 6] = [
        Self::Relevance,
        Self::Newest,
        Self::Downloads,
        Self::Endorsements,
        Self::Updated,
        Self::Name,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Relevance => "最佳匹配",
            Self::Newest => "最新发布",
            Self::Downloads => "下载最多",
            Self::Endorsements => "推荐最多",
            Self::Updated => "最近更新",
            Self::Name => "名称 A–Z",
        }
    }

    fn graphql_field(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Newest => "createdAt",
            Self::Downloads => "downloads",
            Self::Endorsements => "endorsements",
            Self::Updated => "updatedAt",
            Self::Name => "name",
        }
    }

    fn direction(self) -> &'static str {
        match self {
            Self::Name => "ASC",
            _ => "DESC",
        }
    }

    fn available_for(self, has_query: bool) -> bool {
        self != Self::Relevance || has_query
    }

    fn graphql_variable(self) -> Value {
        json!([{
            self.graphql_field(): {
                "direction": self.direction()
            }
        }])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct NexusAccount {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NexusMod {
    #[serde(default, rename = "modId")]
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
    pub category: Option<String>,
    #[serde(default)]
    pub endorsements: u64,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: Option<String>,
    #[serde(default, rename = "createdAt")]
    pub created_at: Option<String>,
    #[serde(default, rename = "adultContent")]
    pub contains_adult_content: bool,
    #[serde(default, rename = "pictureUrl")]
    pub picture_url: Option<String>,
    #[serde(default, rename = "thumbnailUrl")]
    pub thumbnail_url: Option<String>,
    #[serde(default, rename = "thumbnailLargeUrl")]
    pub thumbnail_large_url: Option<String>,
    #[serde(default)]
    pub uploader: Option<NexusUploader>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NexusUploader {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModCategory {
    pub name: String,
}

impl ModCategory {
    fn label(&self) -> &str {
        localize_category(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BrowseRequest {
    query: String,
    mod_id: Option<u64>,
    category: Option<String>,
    sort: ModSort,
    page: usize,
}

impl Default for BrowseRequest {
    fn default() -> Self {
        Self {
            query: String::new(),
            mod_id: None,
            category: None,
            sort: ModSort::default(),
            page: 1,
        }
    }
}

impl BrowseRequest {
    fn is_filtered(&self) -> bool {
        !self.query.is_empty() || self.mod_id.is_some() || self.category.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModPage {
    #[serde(default, rename = "totalCount")]
    pub total_count: u64,
    #[serde(default)]
    pub nodes: Vec<NexusMod>,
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

    fn files_url(&self) -> String {
        format!("{}?tab=files", self.url())
    }

    fn author_name(&self) -> Option<&str> {
        self.author
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                self.uploader
                    .as_ref()
                    .and_then(|uploader| uploader.name.as_deref())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            })
    }

    fn summary_text(&self) -> &str {
        self.summary.as_deref().map(str::trim).unwrap_or_default()
    }

    fn category_label(&self) -> Option<&str> {
        self.category
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(localize_category)
    }

    fn cover_url(&self) -> Option<&str> {
        [
            self.thumbnail_large_url.as_deref(),
            self.thumbnail_url.as_deref(),
            self.picture_url.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|url| is_trusted_cover_url(url))
    }
}

#[derive(Debug, Deserialize)]
struct NexusGame {
    #[serde(default)]
    categories: Vec<ApiCategory>,
}

#[derive(Debug, Deserialize)]
struct ApiCategory {
    #[serde(default)]
    name: String,
    #[serde(default)]
    parent_category: Option<CategoryParent>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum CategoryParent {
    Flag(bool),
    Id(u64),
}

impl CategoryParent {
    fn is_child(&self) -> bool {
        match self {
            Self::Flag(flag) => *flag,
            Self::Id(id) => *id > 0,
        }
    }
}

#[derive(Debug, Deserialize)]
struct GraphqlEnvelope<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

/// Nexus Mods 页面上当前发布的版本号。这里只用于和已安装版本比较，不包含文件下载信息。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct NexusModVersion {
    #[serde(rename = "modId")]
    pub(crate) mod_id: u64,
    #[serde(default)]
    pub(crate) version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct NexusModFile {
    #[serde(rename = "fileId")]
    file_id: u64,
    #[serde(default)]
    version: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    date: u64,
}

#[derive(Debug, Deserialize)]
struct GraphqlError {
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
struct ModsData {
    mods: ModPage,
}

fn localize_category(name: &str) -> &str {
    match name {
        "Miscellaneous" => "杂项",
        "Gameplay Mechanics" => "游戏玩法",
        "Player" => "玩家",
        "Characters" => "角色",
        "Portraits" => "头像",
        "Livestock and Animals" => "牲畜与动物",
        "Pets / Horses" => "宠物与马匹",
        "Modding Tools" => "模组工具",
        "User Interface" => "用户界面",
        "Cheats" => "作弊",
        "Audio" => "音频",
        "Clothing" => "服装",
        "Crops" => "作物",
        "Items" => "物品",
        "Locations" => "地点",
        "Buildings" => "建筑",
        "Events" => "事件",
        "Interiors" => "室内",
        "Dialogue" => "对话",
        "Maps" => "地图",
        "Crafting" => "制作",
        "Furniture" => "家具",
        "New Characters" => "新角色",
        "Visuals and Graphics" => "视觉与画面",
        "Fishing" => "钓鱼",
        "Expansions" => "扩展内容",
        _ => name,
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
        request: BrowseRequest,
        page: ModPage,
    },
    ModsFailed {
        message: String,
        authentication: bool,
    },
}

#[derive(Debug)]
enum CategoryResult {
    Fetched(Vec<ModCategory>),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BrowseError {
    message: String,
    authentication: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BrowseAction {
    None,
    OpenSettings,
    Refresh,
    Retry,
    RetryCategories,
    SubmitSearch,
    SelectCategory(Option<String>),
    SelectSort(ModSort),
    PreviousPage,
    NextPage,
    ResetFilters,
}

#[derive(Default)]
pub struct BrowseState {
    key: Option<String>,
    categories: Vec<ModCategory>,
    categories_loaded: bool,
    categories_error: Option<String>,
    categories_task: Option<Receiver<CategoryResult>>,
    query_input: String,
    request: BrowseRequest,
    mods: Vec<NexusMod>,
    total_count: u64,
    loading: bool,
    has_loaded: bool,
    error: Option<BrowseError>,
    task: Option<Receiver<BrowseResult>>,
    covers: CoverCache,
    reset_scroll: bool,
}

impl BrowseState {
    /// 显示游览页。返回 `true` 表示用户点击了“前往设置”。
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, available_key: Option<&str>) -> bool {
        let ctx = ui.ctx().clone();
        self.covers.poll(&ctx);
        self.poll_fetch(&ctx);
        self.poll_categories(&ctx);
        self.update_key(available_key);
        self.maybe_auto_fetch();
        self.prefetch_covers(&ctx);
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
                    RichText::new("发现并筛选星露谷模组，由 Nexus Mods 提供数据。")
                        .font(theme::regular(14.0))
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(if compact { 14.0 } else { 20.0 });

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
        self.categories.clear();
        self.categories_loaded = false;
        self.categories_error = None;
        self.categories_task = None;
        self.request.page = 1;
        self.mods.clear();
        self.total_count = 0;
        self.loading = false;
        self.has_loaded = false;
        self.error = None;
        self.task = None;
        self.reset_scroll = true;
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
        let busy = self.loading || self.task.is_some();
        self.toolbar(ui, busy, action);
        ui.add_space(10.0);

        if let Some(error) = &self.categories_error {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(error)
                        .font(theme::regular(12.5))
                        .color(theme::WARNING),
                );
                if link_label(ui, "重新加载分类", theme::ACCENT) {
                    *action = BrowseAction::RetryCategories;
                }
            });
            ui.add_space(6.0);
        }

        if busy {
            status_line(
                ui,
                &format!("正在从 Nexus Mods 加载第 {} 页…", self.request.page),
                theme::ACCENT,
            );
        } else if self.has_loaded {
            let prefix = if self.request.is_filtered() {
                "筛选到"
            } else {
                "共"
            };
            status_line(
                ui,
                &format!(
                    "{prefix} {} 个模组 · 第 {} / {} 页 · 每页 {} 个",
                    format_count(self.total_count),
                    format_count(self.request.page as u64),
                    format_count(self.total_pages() as u64),
                    PAGE_SIZE
                ),
                theme::TEXT_SECONDARY,
            );
        }
        ui.add_space(10.0);

        if busy {
            loading_card(ui, compact);
            return;
        }
        if let Some(error) = &self.error {
            error_card(ui, &error.message, error.authentication, action, compact);
            return;
        }
        if !self.has_loaded {
            return;
        }
        if self.total_count == 0 {
            let message = if self.request.is_filtered() {
                "没有找到符合条件的模组。请尝试更换关键词或分类。"
            } else {
                "暂时没有可显示的模组。"
            };
            empty_card(ui, message, action, self.request.is_filtered());
            return;
        }

        let footer_height = 42.0;
        let scroll_height = (ui.available_height() - footer_height).max(100.0);
        let reset_scroll = self.reset_scroll;
        let mut scroll = ScrollArea::vertical()
            .id_salt("browse_mods_scroll")
            .auto_shrink([false, false])
            .max_height(scroll_height);
        if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        let _ = scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let available_width = ui.available_width();
            ui.set_width(available_width);
            let columns = grid_columns(available_width);
            let card_width = grid_card_width(available_width, columns);
            let card_height = grid_card_height(card_width);
            for row in self.mods.chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GRID_GAP;
                    for module in row {
                        let cover = module
                            .cover_url()
                            .map_or(CoverState::Unavailable, |url| self.covers.state(url));
                        mod_card(ui, module, cover, card_width, card_height);
                    }
                });
                ui.add_space(GRID_GAP);
            }
            ui.add_space(2.0);
        });
        self.reset_scroll = false;
        ui.add_space(6.0);
        self.pagination(ui, busy, action);
    }

    fn toolbar(&mut self, ui: &mut Ui, busy: bool, action: &mut BrowseAction) {
        let selected_category = self.request.category.as_deref();
        let selected_sort = self.request.sort;
        let allow_relevance = !self.request.query.is_empty();
        let enabled = !busy;
        if ui.available_width() >= 720.0 {
            let search_width = (ui.available_width() - 500.0).max(220.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if search_field(ui, &mut self.query_input, search_width, enabled) {
                    *action = BrowseAction::SubmitSearch;
                }
                if small_button(ui, Id::unique(SEARCH_BUTTON_ID), "搜索", enabled) {
                    *action = BrowseAction::SubmitSearch;
                }
                if let Some(category) =
                    category_combo(ui, &self.categories, selected_category, enabled)
                {
                    *action = BrowseAction::SelectCategory(category);
                }
                if let Some(sort) = sort_combo(ui, selected_sort, enabled, allow_relevance) {
                    *action = BrowseAction::SelectSort(sort);
                }
                if small_button(ui, Id::unique(REFRESH_BUTTON_ID), "刷新", enabled) {
                    *action = BrowseAction::Refresh;
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let search_width = (ui.available_width() - 66.0).max(140.0);
                if search_field(ui, &mut self.query_input, search_width, enabled) {
                    *action = BrowseAction::SubmitSearch;
                }
                if small_button(ui, Id::unique(SEARCH_BUTTON_ID), "搜索", enabled) {
                    *action = BrowseAction::SubmitSearch;
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.spacing_mut().item_spacing.y = 8.0;
                if let Some(category) =
                    category_combo(ui, &self.categories, selected_category, enabled)
                {
                    *action = BrowseAction::SelectCategory(category);
                }
                if let Some(sort) = sort_combo(ui, selected_sort, enabled, allow_relevance) {
                    *action = BrowseAction::SelectSort(sort);
                }
                if small_button(ui, Id::unique(REFRESH_BUTTON_ID), "刷新", enabled) {
                    *action = BrowseAction::Refresh;
                }
            });
        }
    }

    fn pagination(&self, ui: &mut Ui, busy: bool, action: &mut BrowseAction) {
        let pages = self.total_pages();
        let can_previous = !busy && self.request.page > 1;
        let can_next = !busy && self.request.page < pages;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "第 {} / {} 页 · 每页 {} 个",
                    format_count(self.request.page as u64),
                    format_count(pages as u64),
                    PAGE_SIZE
                ))
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_button(ui, Id::unique(NEXT_PAGE_BUTTON_ID), "下一页", can_next) {
                    *action = BrowseAction::NextPage;
                }
                if small_button(ui, Id::unique(PREV_PAGE_BUTTON_ID), "上一页", can_previous) {
                    *action = BrowseAction::PreviousPage;
                }
            });
        });
    }

    fn poll_fetch(&mut self, ctx: &egui::Context) {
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
                self.loading = false;
                self.error = Some(BrowseError {
                    message: "Nexus Mods 请求意外中断，请重试。".to_owned(),
                    authentication: false,
                });
            }
        }
    }

    fn poll_categories(&mut self, ctx: &egui::Context) {
        let Some(task) = self.categories_task.as_ref() else {
            return;
        };
        match task.try_recv() {
            Ok(CategoryResult::Fetched(categories)) => {
                self.categories_task = None;
                self.categories = categories;
                self.categories_loaded = true;
                self.categories_error = None;
            }
            Ok(CategoryResult::Failed(message)) => {
                self.categories_task = None;
                self.categories_error = Some(message);
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            Err(TryRecvError::Disconnected) => {
                self.categories_task = None;
                self.categories_error = Some("分类列表请求意外中断。".to_owned());
            }
        }
    }

    fn maybe_auto_fetch(&mut self) {
        if self.key.is_none() {
            return;
        }
        if !self.categories_loaded
            && self.categories_task.is_none()
            && self.categories_error.is_none()
        {
            self.start_categories_fetch();
        }
        if self.task.is_none() && !self.loading && self.error.is_none() && !self.has_loaded {
            self.start_fetch();
        }
    }

    fn start_categories_fetch(&mut self) {
        if self.categories_task.is_some() {
            return;
        }
        let Some(key) = self.key.clone() else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = match fetch_categories(&key) {
                Ok(categories) => CategoryResult::Fetched(categories),
                Err(failure) => CategoryResult::Failed(failure.message),
            };
            let _ = sender.send(result);
        });
        self.categories_task = Some(receiver);
    }

    fn start_fetch(&mut self) {
        if self.loading || self.task.is_some() {
            return;
        }
        let Some(key) = self.key.clone() else {
            return;
        };
        self.error = None;
        self.has_loaded = false;
        self.mods.clear();
        self.total_count = 0;
        self.loading = true;
        let request = self.request.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = match fetch_mods(&request, &key) {
                Ok(page) => BrowseResult::ModsFetched { request, page },
                Err(failure) => BrowseResult::ModsFailed {
                    message: failure.message,
                    authentication: failure.authentication,
                },
            };
            let _ = sender.send(result);
        });
        self.task = Some(receiver);
    }

    fn prefetch_covers(&mut self, ctx: &egui::Context) {
        let urls: Vec<String> = self
            .mods
            .iter()
            .filter_map(|module| module.cover_url().map(str::to_owned))
            .collect();
        self.covers.prefetch(ctx, &urls);
    }

    fn handle_result(&mut self, result: BrowseResult) {
        self.loading = false;
        match result {
            BrowseResult::ModsFetched { request, page } => {
                self.total_count = page.total_count;
                let pages = total_pages(page.total_count);
                if request.page > pages {
                    self.request.page = pages;
                    self.start_fetch();
                    return;
                }
                self.request = request;
                self.mods = page.nodes;
                self.has_loaded = true;
                self.error = None;
                self.reset_scroll = true;
            }
            BrowseResult::ModsFailed {
                message,
                authentication,
            } => {
                self.has_loaded = false;
                self.mods.clear();
                self.total_count = 0;
                self.error = Some(BrowseError {
                    message,
                    authentication,
                });
            }
        }
    }

    fn total_pages(&self) -> usize {
        total_pages(self.total_count)
    }

    fn handle_action(&mut self, action: BrowseAction) -> bool {
        if matches!(action, BrowseAction::OpenSettings) {
            return true;
        }
        if self.loading || self.task.is_some() {
            return false;
        }
        match action {
            BrowseAction::OpenSettings => {}
            BrowseAction::Refresh => {
                self.error = None;
                self.categories_error = None;
                self.covers.clear_failed();
                self.start_fetch();
                if self.categories_task.is_none() {
                    self.start_categories_fetch();
                }
            }
            BrowseAction::Retry => {
                self.error = None;
                self.start_fetch();
            }
            BrowseAction::RetryCategories => {
                self.categories_error = None;
                self.start_categories_fetch();
            }
            BrowseAction::SubmitSearch => {
                let input = clean_search(&self.query_input);
                self.query_input = input.clone();
                let previous_query = self.request.query.clone();
                if let Some(mod_id) = parse_mod_reference(&input) {
                    self.request.query.clear();
                    self.request.mod_id = Some(mod_id);
                    self.request.category = None;
                    if self.request.sort == ModSort::Relevance {
                        self.request.sort = ModSort::Downloads;
                    }
                } else {
                    let is_new_query = !input.is_empty() && input != previous_query;
                    let is_cleared = input.is_empty();
                    self.request.query = input;
                    self.request.mod_id = None;
                    if is_new_query {
                        self.request.sort = ModSort::Relevance;
                    } else if is_cleared && self.request.sort == ModSort::Relevance {
                        self.request.sort = ModSort::Downloads;
                    }
                }
                self.request.page = 1;
                self.error = None;
                self.start_fetch();
            }
            BrowseAction::SelectCategory(category) => {
                let category = category.filter(|name| !name.is_empty());
                if self.request.category == category {
                    return false;
                }
                self.request.category = category;
                self.request.page = 1;
                self.error = None;
                self.start_fetch();
            }
            BrowseAction::SelectSort(sort) => {
                if !sort.available_for(!self.request.query.is_empty()) {
                    return false;
                }
                if self.request.sort == sort {
                    return false;
                }
                self.request.sort = sort;
                self.request.page = 1;
                self.error = None;
                self.start_fetch();
            }
            BrowseAction::PreviousPage => {
                if self.request.page > 1 {
                    self.request.page -= 1;
                    self.error = None;
                    self.start_fetch();
                }
            }
            BrowseAction::NextPage => {
                if self.request.page < self.total_pages() {
                    self.request.page += 1;
                    self.error = None;
                    self.start_fetch();
                }
            }
            BrowseAction::ResetFilters => {
                self.query_input.clear();
                self.request.query.clear();
                self.request.mod_id = None;
                self.request.category = None;
                if self.request.sort == ModSort::Relevance {
                    self.request.sort = ModSort::Downloads;
                }
                self.request.page = 1;
                self.error = None;
                self.start_fetch();
            }
            BrowseAction::None => {}
        }
        false
    }
}

enum CoverEntry {
    Loading(Receiver<Result<ColorImage, String>>),
    Ready(TextureHandle),
    Failed,
}

#[derive(Clone, Copy)]
pub(crate) enum CoverState<'a> {
    Ready(&'a TextureHandle),
    Loading,
    Unavailable,
}

#[derive(Default)]
struct CoverCache {
    entries: HashMap<String, CoverEntry>,
    order: VecDeque<String>,
}

impl CoverCache {
    fn poll(&mut self, ctx: &egui::Context) {
        let mut pending = false;
        for (url, entry) in &mut self.entries {
            let CoverEntry::Loading(receiver) = entry else {
                continue;
            };
            match receiver.try_recv() {
                Ok(Ok(image)) => {
                    let name = format!("nexus-cover:{url}");
                    *entry =
                        CoverEntry::Ready(ctx.load_texture(name, image, TextureOptions::LINEAR));
                }
                Ok(Err(_)) => *entry = CoverEntry::Failed,
                Err(TryRecvError::Empty) => pending = true,
                Err(TryRecvError::Disconnected) => *entry = CoverEntry::Failed,
            }
        }
        if pending {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn prefetch(&mut self, ctx: &egui::Context, urls: &[String]) {
        let mut active = self
            .entries
            .values()
            .filter(|entry| matches!(entry, CoverEntry::Loading(_)))
            .count();
        let mut spawned = false;
        for url in urls {
            if active >= MAX_ACTIVE_COVERS {
                break;
            }
            if self.entries.contains_key(url) {
                continue;
            }
            if self.entries.len() >= COVER_CACHE_CAPACITY {
                self.evict_one();
            }
            let url_for_thread = url.clone();
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(fetch_cover_image(&url_for_thread));
            });
            self.entries
                .insert(url.clone(), CoverEntry::Loading(receiver));
            self.order.push_back(url.clone());
            active += 1;
            spawned = true;
        }
        if spawned {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn state(&self, url: &str) -> CoverState<'_> {
        match self.entries.get(url) {
            Some(CoverEntry::Ready(texture)) => CoverState::Ready(texture),
            Some(CoverEntry::Loading(_)) | None => CoverState::Loading,
            Some(CoverEntry::Failed) => CoverState::Unavailable,
        }
    }

    fn clear_failed(&mut self) {
        self.entries
            .retain(|_, entry| !matches!(entry, CoverEntry::Failed));
        let entries = &self.entries;
        self.order.retain(|url| entries.contains_key(url));
    }

    fn evict_one(&mut self) {
        while let Some(oldest) = self.order.pop_front() {
            if self.entries.remove(&oldest).is_some() {
                break;
            }
        }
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
        .user_agent(concat!(
            "LMM/",
            env!("CARGO_PKG_VERSION"),
            " (Stardew Valley mod manager)"
        ))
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

fn fetch_categories(key: &str) -> Result<Vec<ModCategory>, Failure> {
    let url = format!("{API_BASE}/games/{STARDEW_DOMAIN}.json");
    let mut response = http_agent()
        .get(&url)
        .header("apikey", key)
        .header("Accept", "application/json")
        .call()
        .map_err(classify_api_error)?;
    let body = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_string()
        .map_err(|error| Failure {
            message: format!("读取 Nexus Mods 分类列表失败：{error}"),
            authentication: false,
        })?;
    parse_categories_json(&body).map_err(|message| Failure {
        message,
        authentication: false,
    })
}

fn fetch_mods(request: &BrowseRequest, key: &str) -> Result<ModPage, Failure> {
    let body = serde_json::to_vec(&mods_request_body(request)).map_err(|error| Failure {
        message: format!("构建 Nexus Mods 搜索请求失败：{error}"),
        authentication: false,
    })?;
    let mut response = http_agent()
        .post(GRAPHQL_URL)
        .header("apikey", key)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send(body.as_slice())
        .map_err(classify_api_error)?;
    let body = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
        .map_err(|error| Failure {
            message: format!("读取 Nexus Mods 模组列表失败：{error}"),
            authentication: false,
        })?;
    parse_mods_json(&body)
}

/// 批量读取这些模组的当前文件版本。空列表不发出请求。
///
/// Nexus 的 `Mod.version` 字段可能仍是作者手动填写的旧版本；这里改为读取文件列表，
/// 选择最新上传的 MAIN/UPDATE 文件，避免漏报已经上传但页面版本尚未同步的更新。
pub(crate) fn fetch_nexus_mod_versions(
    mod_ids: &[u64],
    key: &str,
) -> Result<Vec<NexusModVersion>, String> {
    if mod_ids.is_empty() {
        return Ok(Vec::new());
    }
    fetch_nexus_mod_versions_at(GRAPHQL_URL, mod_ids, key).map_err(|failure| failure.message)
}

fn fetch_nexus_mod_versions_at(
    url: &str,
    mod_ids: &[u64],
    key: &str,
) -> Result<Vec<NexusModVersion>, Failure> {
    let mod_ids = unique_mod_ids(mod_ids);
    let body =
        serde_json::to_vec(&json!({"query": update_files_query(&mod_ids)})).map_err(|error| {
            Failure {
                message: format!("构建 Nexus Mods 更新检查请求失败：{error}"),
                authentication: false,
            }
        })?;
    let mut response = http_agent()
        .post(url)
        .header("apikey", key)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send(body.as_slice())
        .map_err(classify_api_error)?;
    let body = response
        .body_mut()
        .with_config()
        .limit(UPDATE_RESPONSE_LIMIT)
        .read_to_string()
        .map_err(|error| Failure {
            message: format!("读取 Nexus Mods 更新信息失败：{error}"),
            authentication: false,
        })?;
    let files = parse_update_files_json(&body)?;
    let mut versions = Vec::new();
    for mod_id in mod_ids {
        let alias = format!("m{mod_id}");
        let Some(mod_files) = files.get(&alias) else {
            continue;
        };
        if let Some(version) = select_current_file_version(mod_files) {
            versions.push(NexusModVersion { mod_id, version });
        }
    }
    Ok(versions)
}

fn parse_account_json(body: &str) -> Result<NexusAccount, String> {
    serde_json::from_str(body).map_err(|error| format!("解析 Nexus Mods 验证结果失败：{error}"))
}

fn parse_categories_json(body: &str) -> Result<Vec<ModCategory>, String> {
    let game: NexusGame = serde_json::from_str(body)
        .map_err(|error| format!("解析 Nexus Mods 分类列表失败：{error}"))?;
    Ok(game
        .categories
        .into_iter()
        .filter(|category| {
            category
                .parent_category
                .as_ref()
                .is_some_and(CategoryParent::is_child)
        })
        .filter_map(|category| {
            let name = category.name.trim();
            (!name.is_empty()).then(|| ModCategory {
                name: name.to_owned(),
            })
        })
        .collect())
}

fn parse_mods_json(body: &str) -> Result<ModPage, Failure> {
    let envelope: GraphqlEnvelope<ModsData> =
        serde_json::from_str(body).map_err(|error| Failure {
            message: format!("解析 Nexus Mods 模组列表失败：{error}"),
            authentication: false,
        })?;
    if let Some(error) = envelope.errors.first() {
        return Err(graphql_failure(&error.message));
    }
    envelope.data.map(|data| data.mods).ok_or_else(|| Failure {
        message: "Nexus Mods 未返回模组数据。".to_owned(),
        authentication: false,
    })
}

fn parse_update_files_json(body: &str) -> Result<HashMap<String, Vec<NexusModFile>>, Failure> {
    let envelope: GraphqlEnvelope<HashMap<String, Vec<NexusModFile>>> = serde_json::from_str(body)
        .map_err(|error| Failure {
            message: format!("解析 Nexus Mods 更新文件列表失败：{error}"),
            authentication: false,
        })?;
    if let Some(error) = envelope.errors.first() {
        return Err(graphql_failure(&error.message));
    }
    envelope.data.ok_or_else(|| Failure {
        message: "Nexus Mods 未返回更新文件信息。".to_owned(),
        authentication: false,
    })
}

fn select_current_file_version(files: &[NexusModFile]) -> Option<String> {
    let mut current: Vec<&NexusModFile> = files
        .iter()
        .filter(|file| {
            let category = file.category.trim();
            !category.eq_ignore_ascii_case("OLD_VERSION")
                && !category.eq_ignore_ascii_case("ARCHIVED")
                && !category.eq_ignore_ascii_case("REMOVED")
        })
        .collect();
    if current.iter().any(|file| is_primary_update_file(file)) {
        current.retain(|file| is_primary_update_file(file));
    }
    let latest = current.into_iter().max_by(|left, right| {
        left.date
            .cmp(&right.date)
            .then_with(|| left.file_id.cmp(&right.file_id))
    })?;
    let version = latest.version.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

fn is_primary_update_file(file: &NexusModFile) -> bool {
    let category = file.category.trim();
    category.eq_ignore_ascii_case("MAIN") || category.eq_ignore_ascii_case("UPDATE")
}

fn graphql_failure(message: &str) -> Failure {
    let message = message.trim();
    let lower = message.to_ascii_lowercase();
    if lower.contains("api key")
        || lower.contains("unauthorized")
        || lower.contains("authentication")
    {
        Failure {
            message: "Nexus API Key 无效或已过期，请前往设置页重新配置。".to_owned(),
            authentication: true,
        }
    } else if lower.contains("rate limit") || lower.contains("quota") {
        Failure {
            message: "Nexus Mods 请求过于频繁，请稍后再试。".to_owned(),
            authentication: false,
        }
    } else if message.is_empty() {
        Failure {
            message: "Nexus Mods 返回了未知错误。".to_owned(),
            authentication: false,
        }
    } else {
        Failure {
            message: format!("Nexus Mods 返回错误：{message}"),
            authentication: false,
        }
    }
}

fn mods_request_body(request: &BrowseRequest) -> Value {
    let offset = request.page.saturating_sub(1).saturating_mul(PAGE_SIZE) as u64;
    json!({
        "query": MODS_QUERY,
        "variables": {
            "filter": mods_filter(request),
            "sort": request.sort.graphql_variable(),
            "offset": offset,
            "count": PAGE_SIZE as u64,
        }
    })
}

fn unique_mod_ids(mod_ids: &[u64]) -> Vec<u64> {
    let mut unique = Vec::with_capacity(mod_ids.len());
    for mod_id in mod_ids {
        if !unique.contains(mod_id) {
            unique.push(*mod_id);
        }
    }
    unique
}

fn update_files_query(mod_ids: &[u64]) -> String {
    let mut query = String::from("query InstalledModFiles {");
    for mod_id in mod_ids {
        query.push_str(&format!(
            "\n  m{mod_id}: modFiles(modId: \"{mod_id}\", gameId: \"{STARDEW_GAME_ID}\") {{ fileId version category date }}"
        ));
    }
    query.push_str("\n}");
    query
}

fn mods_filter(request: &BrowseRequest) -> Value {
    if let Some(mod_id) = request.mod_id {
        let mut filter = json!({
            "op": "AND",
            "gameDomainName": [{"value": STARDEW_DOMAIN, "op": "EQUALS"}],
            "gameId": [{"value": STARDEW_GAME_ID.to_string(), "op": "EQUALS"}],
            "modId": [{"value": mod_id.to_string(), "op": "EQUALS"}],
            "adultContent": [{"value": false, "op": "EQUALS"}]
        });
        if let Some(category) = request
            .category
            .as_deref()
            .map(str::trim)
            .filter(|category| !category.is_empty())
        {
            filter["categoryName"] = json!([{"value": category, "op": "EQUALS"}]);
        }
        return filter;
    }

    let mut clauses = vec![
        json!({
            "gameDomainName": [{"value": STARDEW_DOMAIN, "op": "EQUALS"}]
        }),
        json!({
            "adultContent": [{"value": false, "op": "EQUALS"}]
        }),
    ];
    if let Some(category) = request
        .category
        .as_deref()
        .map(str::trim)
        .filter(|category| !category.is_empty())
    {
        clauses.push(json!({
            "categoryName": [{"value": category, "op": "EQUALS"}]
        }));
    }
    if !request.query.is_empty() {
        clauses.push(json!({
            "op": "OR",
            "filter": [
                {"nameStemmed": [{"value": request.query, "op": "MATCHES"}]},
                {"description": [{"value": request.query, "op": "MATCHES"}]}
            ]
        }));
    }
    json!({"op": "AND", "filter": clauses})
}

fn clean_search(raw: &str) -> String {
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    normalized
        .chars()
        .take(SEARCH_CHAR_LIMIT)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn parse_mod_reference(raw: &str) -> Option<u64> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let numeric = text.strip_prefix('#').map(str::trim).unwrap_or(text);
    if !numeric.is_empty() && numeric.chars().all(|character| character.is_ascii_digit()) {
        return numeric.parse::<u64>().ok().filter(|id| *id > 0);
    }
    if !text.to_ascii_lowercase().contains("nexusmods.com") {
        return None;
    }
    let path = text.split(['?', '#']).next().unwrap_or(text);
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    if !parts.any(|part| part.eq_ignore_ascii_case("mods")) {
        return None;
    }
    let id_part = parts.next()?;
    if id_part.is_empty() || !id_part.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    id_part.parse::<u64>().ok().filter(|id| *id > 0)
}

fn total_pages(total_count: u64) -> usize {
    let pages = total_count.div_ceil(PAGE_SIZE as u64).max(1);
    pages.min(usize::MAX as u64) as usize
}

fn is_trusted_cover_url(url: &str) -> bool {
    (url.starts_with("https://images.nexusmods.com/")
        || url.starts_with("https://staticdelivery.nexusmods.com/"))
        && !url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

fn fetch_cover_image(url: &str) -> Result<ColorImage, String> {
    if !is_trusted_cover_url(url) {
        return Err("封面地址不在允许的 Nexus Mods 图片域名内。".to_owned());
    }
    let mut response = http_agent()
        .get(url)
        .header("Accept", "image/webp,image/png,image/jpeg,image/*;q=0.8")
        .call()
        .map_err(|error| format!("下载封面失败：{error}"))?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_COVER_BYTES)
        .read_to_vec()
        .map_err(|error| format!("读取封面失败：{error}"))?;
    decode_cover(&bytes)
}

#[derive(Deserialize)]
struct NexusModCoverResponse {
    #[serde(default)]
    picture_url: Option<String>,
    #[serde(default)]
    thumbnail_url: Option<String>,
}

/// 按 Nexus 模组尾号读取封面地址并解码。管理页用它异步补充本地模组包的封面。
pub(crate) fn fetch_nexus_mod_cover(mod_id: u64, key: &str) -> Result<ColorImage, String> {
    let url = format!("{API_BASE}/games/{STARDEW_DOMAIN}/mods/{mod_id}.json");
    let mut response = http_agent()
        .get(&url)
        .header("apikey", key)
        .header("Accept", "application/json")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(401 | 403) => "Nexus API Key 无效或无权读取封面。",
            ureq::Error::StatusCode(404) => "Nexus 未找到对应的模组封面。",
            ureq::Error::StatusCode(429) => "Nexus 请求过于频繁，暂时无法读取封面。",
            _ => "读取 Nexus 模组信息失败，暂时无法加载封面。",
        })?;
    let body = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|_| "读取 Nexus 模组信息失败，暂时无法加载封面。".to_owned())?;
    let info: NexusModCoverResponse =
        serde_json::from_str(&body).map_err(|_| "解析 Nexus 模组封面信息失败。".to_owned())?;
    let cover_url = info
        .picture_url
        .or(info.thumbnail_url)
        .filter(|url| is_trusted_cover_url(url))
        .ok_or_else(|| "Nexus 没有返回可用的模组封面。".to_owned())?;
    fetch_cover_image(&cover_url)
}

fn decode_cover(bytes: &[u8]) -> Result<ColorImage, String> {
    let image = image::load_from_memory(bytes).map_err(|error| format!("解码封面失败：{error}"))?;
    let thumbnail = if image.width() > 640 || image.height() > 360 {
        image.thumbnail(640, 360)
    } else {
        image
    };
    let rgba = thumbnail.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("封面图片尺寸为空。".to_owned());
    }
    Ok(ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        rgba.as_raw(),
    ))
}

pub(crate) fn cover_uv(texture_size: Vec2, target_aspect: f32) -> Rect {
    if texture_size.x <= 0.0 || texture_size.y <= 0.0 || target_aspect <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    }
    let image_aspect = texture_size.x / texture_size.y;
    if image_aspect > target_aspect {
        let visible = target_aspect / image_aspect;
        let margin = (1.0 - visible) / 2.0;
        Rect::from_min_max(pos2(margin, 0.0), pos2(1.0 - margin, 1.0))
    } else {
        let visible = image_aspect / target_aspect;
        let margin = (1.0 - visible) / 2.0;
        Rect::from_min_max(pos2(0.0, margin), pos2(1.0, 1.0 - margin))
    }
}

fn grid_columns(width: f32) -> usize {
    if width >= 760.0 {
        3
    } else if width >= 470.0 {
        2
    } else {
        1
    }
}

fn grid_card_width(width: f32, columns: usize) -> f32 {
    let gap_total = GRID_GAP * columns.saturating_sub(1) as f32;
    ((width - gap_total) / columns.max(1) as f32)
        .max(160.0)
        .floor()
}

fn grid_card_height(card_width: f32) -> f32 {
    let inner_width = (card_width - 20.0).max(100.0);
    let cover_height = (inner_width / COVER_ASPECT).round();
    20.0 + cover_height + 10.0 + 44.0 + 3.0 + 18.0 + 5.0 + 36.0 + 8.0 + CARD_FOOTER_HEIGHT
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
    if value.is_empty() {
        return None;
    }
    if let Some((date, _)) = value.split_once('T') {
        let date = date.trim();
        return (!date.is_empty()).then(|| date.to_owned());
    }
    let date = value.split_whitespace().next().unwrap_or(value).trim();
    let mut parts = date.split('/');
    if let (Some(month), Some(day), Some(year), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && year.len() == 4
        && year.chars().all(|character| character.is_ascii_digit())
        && month.chars().all(|character| character.is_ascii_digit())
        && day.chars().all(|character| character.is_ascii_digit())
    {
        return Some(format!(
            "{year}-{:0>2}-{:0>2}",
            month.trim_start_matches('0'),
            day.trim_start_matches('0')
        ));
    }
    Some(date.to_owned())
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

pub(crate) fn link_label(ui: &mut Ui, text: &str, color: Color32) -> bool {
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

pub(crate) fn small_button(ui: &mut Ui, id: Id, label: &str, enabled: bool) -> bool {
    let font = theme::regular(TOOLBAR_FONT_SIZE);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::BLACK);
    let (rect, _) = ui.allocate_exact_size(
        vec2((galley.size().x + 26.0).max(48.0), TOOLBAR_CONTROL_HEIGHT),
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

fn search_field(ui: &mut Ui, text: &mut String, width: f32, submit_enabled: bool) -> bool {
    let input_id = Id::unique(SEARCH_INPUT_ID);
    let focused = ui.memory(|memory| memory.has_focus(input_id));
    let mut submitted = false;
    ui.allocate_ui_with_layout(
        vec2(width, TOOLBAR_CONTROL_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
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
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.set_width((width - 24.0).max(80.0));
                    let response = ui.add(
                        TextEdit::singleline(text)
                            .id(input_id)
                            .frame(Frame::NONE)
                            .font(theme::regular(14.0))
                            .text_color(theme::TEXT_PRIMARY)
                            .hint_text(
                                RichText::new("搜索名称、描述或 N 网尾号…")
                                    .font(theme::regular(14.0))
                                    .color(theme::TEXT_MUTED),
                            )
                            .margin(Margin::ZERO)
                            .desired_width(f32::INFINITY)
                            .char_limit(SEARCH_CHAR_LIMIT),
                    );
                    let enter_pressed = ui.input(|input| input.key_pressed(Key::Enter));
                    if submit_enabled
                        && enter_pressed
                        && (response.has_focus() || response.lost_focus())
                    {
                        submitted = true;
                    }
                });
        },
    );
    submitted
}

fn category_combo(
    ui: &mut Ui,
    categories: &[ModCategory],
    selected: Option<&str>,
    enabled: bool,
) -> Option<Option<String>> {
    let mut chosen = None;
    let popup_style = ui.style().as_ref().clone();
    let selected_label = selected
        .map(|name| format!("分类：{}", localize_category(name)))
        .unwrap_or_else(|| "分类：全部分类".to_owned());
    let _ = ui.scope(|ui| {
        style_combo_button(ui);
        ui.add_enabled_ui(enabled, |ui| {
            ComboBox::from_id_salt("browse_category_combo")
                .width(220.0)
                .height(420.0)
                .popup_style(popup_style.into())
                .selected_text(
                    RichText::new(selected_label)
                        .font(theme::regular(TOOLBAR_FONT_SIZE))
                        .color(theme::TEXT_PRIMARY),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(selected.is_none(), "全部分类")
                        .clicked()
                    {
                        chosen = Some(None);
                    }
                    ui.add_space(3.0);
                    ui.columns(2, |columns| {
                        for (index, category) in categories.iter().enumerate() {
                            let column = &mut columns[index % 2];
                            let response = column.selectable_label(
                                selected == Some(category.name.as_str()),
                                category.label(),
                            );
                            if response.on_hover_text(category.name.as_str()).clicked() {
                                chosen = Some(Some(category.name.clone()));
                            }
                        }
                    });
                });
        });
    });
    chosen
}

fn sort_combo(
    ui: &mut Ui,
    selected: ModSort,
    enabled: bool,
    allow_relevance: bool,
) -> Option<ModSort> {
    let mut chosen = None;
    let popup_style = ui.style().as_ref().clone();
    let _ = ui.scope(|ui| {
        style_combo_button(ui);
        ui.add_enabled_ui(enabled, |ui| {
            ComboBox::from_id_salt("browse_sort_combo")
                .width(136.0)
                .popup_style(popup_style.into())
                .selected_text(
                    RichText::new(format!("排序：{}", selected.label()))
                        .font(theme::regular(TOOLBAR_FONT_SIZE))
                        .color(theme::TEXT_PRIMARY),
                )
                .show_ui(ui, |ui| {
                    for sort in ModSort::ALL
                        .into_iter()
                        .filter(|sort| sort.available_for(allow_relevance))
                    {
                        if ui
                            .selectable_label(selected == sort, sort.label())
                            .clicked()
                        {
                            chosen = Some(sort);
                        }
                    }
                });
        });
    });
    chosen
}

fn style_combo_button(ui: &mut Ui) {
    ui.spacing_mut().interact_size.y = TOOLBAR_CONTROL_HEIGHT;
    let widgets = &mut ui.style_mut().visuals.widgets;
    let radius = CornerRadius::same(10);
    widgets.noninteractive.bg_fill = theme::FIELD_BG;
    widgets.noninteractive.weak_bg_fill = theme::FIELD_BG;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, theme::FIELD_BORDER);
    widgets.noninteractive.fg_stroke = Stroke::new(1.5, theme::TEXT_MUTED);
    widgets.noninteractive.corner_radius = radius;
    widgets.noninteractive.expansion = 0.0;
    widgets.inactive.bg_fill = theme::FIELD_BG;
    widgets.inactive.weak_bg_fill = theme::FIELD_BG;
    widgets.inactive.bg_stroke = Stroke::new(1.0, theme::FIELD_BORDER);
    widgets.inactive.fg_stroke = Stroke::new(1.5, theme::TEXT_SECONDARY);
    widgets.inactive.corner_radius = radius;
    widgets.inactive.expansion = 0.0;
    widgets.hovered.bg_fill = Color32::from_rgb(240, 242, 250);
    widgets.hovered.weak_bg_fill = Color32::from_rgb(240, 242, 250);
    widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(198, 205, 224));
    widgets.hovered.fg_stroke = Stroke::new(1.5, theme::TEXT_PRIMARY);
    widgets.hovered.corner_radius = radius;
    widgets.hovered.expansion = 0.0;
    widgets.active.bg_fill = Color32::from_rgb(232, 235, 247);
    widgets.active.weak_bg_fill = Color32::from_rgb(232, 235, 247);
    widgets.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(198, 205, 224));
    widgets.active.fg_stroke = Stroke::new(1.5, theme::TEXT_PRIMARY);
    widgets.active.corner_radius = radius;
    widgets.active.expansion = 0.0;
    widgets.open.bg_fill = theme::CARD_BG;
    widgets.open.weak_bg_fill = theme::CARD_BG;
    widgets.open.bg_stroke = Stroke::new(1.5, theme::ACCENT);
    widgets.open.fg_stroke = Stroke::new(1.5, theme::ACCENT);
    widgets.open.corner_radius = radius;
    widgets.open.expansion = 0.0;
}

fn clamped_text(ui: &mut Ui, text: &str, font: FontId, color: Color32, max_rows: usize) {
    if text.is_empty() {
        return;
    }
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = TextWrapping {
        max_width: ui.available_width(),
        max_rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

fn download_button_id(module_id: u64) -> Id {
    Id::unique(("browse_mod_download", module_id))
}

fn measure_text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, Color32::BLACK)
        .size()
        .x
}

fn footer_download_width(ui: &Ui) -> f32 {
    (measure_text_width(ui, "下载", theme::regular(CARD_FOOTER_FONT_SIZE)) + 11.0).max(34.0)
}

fn footer_stats_layout(
    ui: &Ui,
    footer_width: f32,
    stats: &str,
    download_width: f32,
) -> (&'static str, f32, f32) {
    const ARROW_LABEL: &str = "查看 ↗";
    const PLAIN_LABEL: &str = "查看";
    let gap_total = CARD_FOOTER_GAP * 2.0;
    let font = theme::regular(CARD_FOOTER_FONT_SIZE);
    let arrow_width = measure_text_width(ui, ARROW_LABEL, font.clone());
    let plain_width = measure_text_width(ui, PLAIN_LABEL, font);
    let arrow_available = (footer_width - download_width - arrow_width - gap_total - 1.0).max(0.0);
    for size in [CARD_FOOTER_FONT_SIZE, 11.0, 10.5] {
        if measure_text_width(ui, stats, theme::regular(size)) <= arrow_available {
            return (ARROW_LABEL, size, arrow_available);
        }
    }
    let plain_available = (footer_width - download_width - plain_width - gap_total - 1.0).max(0.0);
    for size in [CARD_FOOTER_FONT_SIZE, 11.0, 10.5, 10.0] {
        if measure_text_width(ui, stats, theme::regular(size)) <= plain_available {
            return (PLAIN_LABEL, size, plain_available);
        }
    }
    (PLAIN_LABEL, 10.0, plain_available)
}

fn footer_download_button(ui: &mut Ui, id: Id) -> bool {
    let font = theme::regular(CARD_FOOTER_FONT_SIZE);
    let galley = ui
        .painter()
        .layout_no_wrap("下载".to_owned(), font, Color32::WHITE);
    let width = (galley.size().x + 11.0).max(34.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let keyboard = response.has_focus()
        && ui.input(|input| input.key_pressed(Key::Enter) || input.key_pressed(Key::Space));
    let clicked = response.clicked() || keyboard;
    let hover =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.10);
    let pressed = response.is_pointer_button_down_on();
    let fill = if pressed {
        theme::ACCENT_DEEP
    } else {
        theme::mix(theme::ACCENT, theme::ACCENT_LIGHT, hover)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    painter.galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        Color32::WHITE,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(10),
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(132, 117, 250, 180)),
            StrokeKind::Outside,
        );
    }
    let _ = response.on_hover_text("在浏览器中打开文件下载页");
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
                RichText::new("正在从 Nexus Mods 获取模组，请稍候…")
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_SECONDARY),
            );
        });
        ui.add_space(if compact { 12.0 } else { 18.0 });
    });
}

fn empty_card(ui: &mut Ui, message: &str, action: &mut BrowseAction, show_reset: bool) {
    state_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(message)
                    .font(theme::regular(14.0))
                    .color(theme::TEXT_SECONDARY),
            );
            if show_reset {
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(
                    vec2(132.0, 42.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if action_button(
                            ui,
                            Id::unique(RESET_FILTERS_BUTTON_ID),
                            "清除筛选",
                            ButtonKind::Primary,
                            true,
                        ) {
                            *action = BrowseAction::ResetFilters;
                        }
                    },
                );
            }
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

fn mod_card(ui: &mut Ui, module: &NexusMod, cover: CoverState<'_>, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    let hover = ui.ctx().animate_bool_with_time(
        Id::unique(("browse_mod_card_hover", module.mod_id)),
        hovered,
        0.12,
    );
    let fill = theme::mix(theme::CARD_BG, Color32::from_rgb(247, 246, 255), hover);
    let border = theme::mix(theme::CARD_BORDER, Color32::from_rgb(188, 181, 240), hover);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(18), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(18),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let inner_rect = rect.shrink(10.0);
    let _ = ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::top_down(Align::LEFT)),
        |ui| {
            ui.set_width(inner_rect.width());
            let cover_size = vec2(
                inner_rect.width(),
                (inner_rect.width() / COVER_ASPECT).round(),
            );
            let (cover_rect, _) = ui.allocate_exact_size(cover_size, Sense::hover());
            match cover {
                CoverState::Ready(texture) => {
                    let uv = cover_uv(texture.resolution_vec2(), COVER_ASPECT);
                    let image =
                        egui::Image::from_texture((texture.id(), texture.resolution_vec2()))
                            .fit_to_exact_size(cover_rect.size())
                            .uv(uv)
                            .corner_radius(CornerRadius::same(12));
                    let _ = ui.put(cover_rect, image);
                }
                CoverState::Loading | CoverState::Unavailable => {
                    let painter = ui.painter();
                    painter.rect_filled(
                        cover_rect,
                        CornerRadius::same(12),
                        Color32::from_rgb(241, 239, 252),
                    );
                    painter.rect_stroke(
                        cover_rect,
                        CornerRadius::same(12),
                        Stroke::new(1.0, Color32::from_rgb(227, 223, 245)),
                        StrokeKind::Inside,
                    );
                    icons::paint_sparkle(
                        painter,
                        cover_rect.center() - vec2(0.0, 6.0),
                        15.0,
                        Color32::from_rgb(150, 142, 224),
                    );
                    painter.text(
                        pos2(cover_rect.center().x, cover_rect.center().y + 25.0),
                        Align2::CENTER_CENTER,
                        if matches!(cover, CoverState::Loading) {
                            "封面加载中"
                        } else {
                            "暂无封面"
                        },
                        theme::regular(11.0),
                        theme::TEXT_MUTED,
                    );
                }
            }

            ui.add_space(10.0);
            let title = module.display_name();
            clamped_text(ui, &title, theme::bold(15.5), theme::TEXT_PRIMARY, 2);
            ui.add_space(3.0);

            let mut meta_parts = Vec::new();
            if let Some(author) = module.author_name() {
                meta_parts.push(format!("作者 {author}"));
            }
            if let Some(category) = module.category_label() {
                meta_parts.push(category.to_owned());
            }
            let meta = meta_parts.join(" · ");
            clamped_text(ui, &meta, theme::regular(11.5), theme::TEXT_MUTED, 1);
            ui.add_space(5.0);
            clamped_text(
                ui,
                module.summary_text(),
                theme::regular(12.5),
                theme::TEXT_SECONDARY,
                2,
            );

            let remaining = ui.available_height() - CARD_FOOTER_HEIGHT;
            if remaining > 0.0 {
                ui.add_space(remaining);
            }
            let footer_width = ui.available_width();
            let stats_text = format!(
                "下载 {} · 推荐 {}",
                format_count(module.downloads),
                format_count(module.endorsements)
            );
            let download_width = footer_download_width(ui);
            let (view_label, stats_font_size, stats_width) =
                footer_stats_layout(ui, footer_width, &stats_text, download_width);
            ui.allocate_ui_with_layout(
                vec2(footer_width, CARD_FOOTER_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = CARD_FOOTER_GAP;
                    ui.allocate_ui_with_layout(
                        vec2(stats_width, 18.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            clamped_text(
                                ui,
                                &stats_text,
                                theme::regular(stats_font_size),
                                theme::TEXT_SECONDARY,
                                1,
                            );
                        },
                    );
                    let view = ui
                        .add(
                            Label::new(
                                RichText::new(view_label)
                                    .font(theme::regular(CARD_FOOTER_FONT_SIZE))
                                    .color(theme::ACCENT),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("打开 Nexus 模组页面");
                    if view.clicked() {
                        ui.ctx().open_url(OpenUrl::new_tab(module.url()));
                    }
                    if footer_download_button(ui, download_button_id(module.mod_id)) {
                        ui.ctx().open_url(OpenUrl::new_tab(module.files_url()));
                    }
                },
            );
        },
    );

    let footer_top = inner_rect.bottom() - CARD_FOOTER_HEIGHT;
    let body_rect = Rect::from_min_max(rect.min, pos2(rect.max.x, footer_top - 2.0));
    let response = ui
        .interact(
            body_rect,
            Id::unique(("browse_mod_card", module.mod_id)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    let response = response.on_hover_text(card_tooltip(module));
    if response.clicked() {
        ui.ctx().open_url(OpenUrl::new_tab(module.url()));
    }
}

fn card_tooltip(module: &NexusMod) -> String {
    let mut lines = vec![module.display_name()];
    let mut meta = Vec::new();
    if let Some(author) = module.author_name() {
        meta.push(format!("作者：{author}"));
    }
    if let Some(version) = module
        .version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        meta.push(format!("版本：{version}"));
    }
    if let Some(category) = module.category_label() {
        meta.push(format!("分类：{category}"));
    }
    if let Some(date) = short_date(
        module
            .updated_at
            .as_deref()
            .or(module.created_at.as_deref()),
    ) {
        meta.push(format!("更新于 {date}"));
    }
    if !meta.is_empty() {
        lines.push(meta.join(" · "));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Cursor, Read, Write},
        net::TcpListener,
        sync::atomic::{AtomicU64, Ordering},
        thread,
        time::{SystemTime, UNIX_EPOCH},
    };

    use eframe::egui::{Event, Modifiers, OutputCommand, PointerButton, Pos2, RawInput};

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

    fn sample_mod_json(index: usize) -> Value {
        json!({
            "modId": 1000u64 + index as u64,
            "name": format!("Automate {index}"),
            "summary": "Helps automate machines and chests on the farm.",
            "version": "1.2.3",
            "author": "Pathoschild",
            "category": if index % 2 == 0 { "Gameplay Mechanics" } else { "Modding Tools" },
            "endorsements": 100 + index,
            "downloads": 1_000_000u64 - index as u64,
            "createdAt": "04/01/2023 00:00:00",
            "updatedAt": "03/15/2026 16:16:41",
            "adultContent": false,
            "uploader": { "name": "Uploader" }
        })
    }

    fn sample_page(total_count: u64, count: usize) -> ModPage {
        let nodes: Vec<Value> = (0..count).map(sample_mod_json).collect();
        let body = json!({
            "data": {
                "mods": {
                    "totalCount": total_count,
                    "nodes": nodes
                }
            }
        });
        parse_mods_json(&body.to_string()).expect("parse sample mods")
    }

    fn loaded_state(total_count: u64, count: usize) -> BrowseState {
        let page = sample_page(total_count, count);
        BrowseState {
            key: Some("test-key".to_owned()),
            categories: vec![
                ModCategory {
                    name: "Gameplay Mechanics".to_owned(),
                },
                ModCategory {
                    name: "Modding Tools".to_owned(),
                },
            ],
            categories_loaded: true,
            mods: page.nodes,
            total_count: page.total_count,
            has_loaded: true,
            ..BrowseState::default()
        }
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

    fn run_browse_output(
        ctx: &egui::Context,
        state: &mut BrowseState,
        key: Option<&str>,
        events: Vec<Event>,
        time: f64,
    ) -> egui::FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 720.0))),
            events,
            time: Some(time),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    let _ = state.show(ui, ui.max_rect(), key);
                });
        })
    }

    fn click_browse_target(
        ctx: &egui::Context,
        state: &mut BrowseState,
        key: Option<&str>,
        target: Pos2,
        time: f64,
    ) -> Vec<OutputCommand> {
        let press = Event::PointerButton {
            pos: target,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        let release = Event::PointerButton {
            pos: target,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        };
        let mut commands = Vec::new();
        for (events, at) in [
            (vec![Event::PointerMoved(target)], time),
            (vec![press], time + 0.05),
            (vec![release], time + 0.10),
            (Vec::new(), time + 0.25),
        ] {
            let mut output = run_browse_output(ctx, state, key, events, at);
            commands.extend(std::mem::take(&mut output.platform_output.commands));
            output.drop_without_applying_deltas();
        }
        commands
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

    fn collect_text_colors(shape: &egui::Shape, needle: &str, colors: &mut Vec<Color32>) {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == needle => {
                if let Some(section) = text.galley.job.sections.first() {
                    colors.push(section.format.color);
                }
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text_colors(shape, needle, colors);
                }
            }
            _ => {}
        }
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn sort_options_match_graphql_fields_and_directions() {
        assert_eq!(
            ModSort::ALL.map(ModSort::label),
            [
                "最佳匹配",
                "最新发布",
                "下载最多",
                "推荐最多",
                "最近更新",
                "名称 A–Z"
            ]
        );
        assert_eq!(ModSort::Relevance.graphql_field(), "relevance");
        assert_eq!(ModSort::Relevance.direction(), "DESC");
        assert!(!ModSort::Relevance.available_for(false));
        assert!(ModSort::Relevance.available_for(true));
        assert_eq!(ModSort::Newest.graphql_field(), "createdAt");
        assert_eq!(ModSort::Downloads.graphql_field(), "downloads");
        assert_eq!(ModSort::Endorsements.graphql_field(), "endorsements");
        assert_eq!(ModSort::Updated.graphql_field(), "updatedAt");
        assert_eq!(ModSort::Name.graphql_field(), "name");
        assert_eq!(ModSort::Name.direction(), "ASC");
        assert_eq!(ModSort::Downloads.direction(), "DESC");
        assert_eq!(ModSort::default(), ModSort::Downloads);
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
    fn mod_json_parsing_and_cover_fallback_work() {
        let mut node = sample_mod_json(0);
        node["pictureUrl"] =
            json!("https://staticdelivery.nexusmods.com/mods/1303/images/1063.png");
        node["thumbnailUrl"] = json!("https://example.invalid/thumb.png");
        node["thumbnailLargeUrl"] =
            json!("https://images.nexusmods.com/mod-images/1303/t/large/1063.webp");
        let body = json!({
            "data": {
                "mods": {
                    "totalCount": 1,
                    "nodes": [node]
                }
            }
        });
        let page = parse_mods_json(&body.to_string()).expect("parse mod with cover");
        let module = &page.nodes[0];
        assert_eq!(page.total_count, 1);
        assert_eq!(module.display_name(), "Automate 0");
        assert_eq!(module.mod_id, 1000);
        assert_eq!(module.author_name(), Some("Pathoschild"));
        assert_eq!(module.category_label(), Some("游戏玩法"));
        assert_eq!(module.downloads, 1_000_000);
        assert_eq!(module.endorsements, 100);
        assert_eq!(
            module.url(),
            "https://www.nexusmods.com/stardewvalley/mods/1000"
        );
        assert_eq!(
            module.files_url(),
            "https://www.nexusmods.com/stardewvalley/mods/1000?tab=files"
        );
        assert_eq!(
            short_date(module.updated_at.as_deref()).as_deref(),
            Some("2026-03-15")
        );
        assert_eq!(
            module.cover_url(),
            Some("https://images.nexusmods.com/mod-images/1303/t/large/1063.webp")
        );

        node["thumbnailLargeUrl"] = json!("https://example.invalid/large.webp");
        let body = json!({
            "data": {
                "mods": {
                    "totalCount": 1,
                    "nodes": [node]
                }
            }
        });
        let fallback = parse_mods_json(&body.to_string()).expect("parse fallback cover");
        assert_eq!(
            fallback.nodes[0].cover_url(),
            Some("https://staticdelivery.nexusmods.com/mods/1303/images/1063.png")
        );

        let minimal = parse_mods_json(
            r#"{"data":{"mods":{"totalCount":1,"nodes":[{"modId":7,"uploader":{"name":"FallbackUploader"}}]}}}"#,
        )
        .expect("parse minimal mod");
        assert_eq!(minimal.nodes[0].display_name(), "模组 #7");
        assert_eq!(minimal.nodes[0].author_name(), Some("FallbackUploader"));
        assert_eq!(minimal.nodes[0].downloads, 0);
        assert_eq!(minimal.nodes[0].cover_url(), None);

        let failure =
            parse_mods_json(r#"{"errors":[{"message":"Please provide a valid API Key"}]}"#)
                .expect_err("GraphQL errors must be surfaced");
        assert!(failure.authentication);
    }

    #[test]
    fn categories_skip_the_game_root_and_use_chinese_labels() {
        let categories = parse_categories_json(
            r#"{
                "id": 1303,
                "name": "Stardew Valley",
                "categories": [
                    {"category_id": 1, "name": "Stardew Valley", "parent_category": false},
                    {"category_id": 2, "name": "Miscellaneous", "parent_category": 1},
                    {"category_id": 3, "name": "Gameplay Mechanics", "parent_category": 1},
                    {"category_id": 24, "name": "New Characters", "parent_category": 5}
                ]
            }"#,
        )
        .expect("parse categories");
        assert_eq!(
            categories
                .iter()
                .map(|category| category.name.as_str())
                .collect::<Vec<_>>(),
            ["Miscellaneous", "Gameplay Mechanics", "New Characters"]
        );
        assert_eq!(categories[0].label(), "杂项");
        assert_eq!(categories[1].label(), "游戏玩法");
        assert_eq!(categories[2].label(), "新角色");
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
    fn mods_request_pages_search_categories_and_sorting() {
        let request = BrowseRequest {
            query: "automate".to_owned(),
            mod_id: None,
            category: Some("Gameplay Mechanics".to_owned()),
            sort: ModSort::Endorsements,
            page: 3,
        };
        let body = mods_request_body(&request);
        assert_eq!(body["variables"]["count"], json!(15));
        assert_eq!(body["variables"]["offset"], json!(30));
        assert_eq!(
            body["variables"]["sort"][0]["endorsements"]["direction"],
            "DESC"
        );
        let filter = &body["variables"]["filter"];
        assert_eq!(filter["op"], "AND");
        let clauses = filter["filter"].as_array().expect("filter clauses");
        let game = clauses
            .iter()
            .find(|clause| clause.get("gameDomainName").is_some())
            .expect("game clause");
        assert_eq!(game["gameDomainName"][0]["value"], "stardewvalley");
        let adult = clauses
            .iter()
            .find(|clause| clause.get("adultContent").is_some())
            .expect("adult clause");
        assert_eq!(adult["adultContent"][0]["value"], false);
        let category = clauses
            .iter()
            .find(|clause| clause.get("categoryName").is_some())
            .expect("category clause");
        assert_eq!(category["categoryName"][0]["value"], "Gameplay Mechanics");
        assert_eq!(category["categoryName"][0]["op"], "EQUALS");
        let search = clauses
            .iter()
            .find(|clause| clause["op"] == "OR")
            .expect("search clause");
        assert_eq!(search["filter"][0]["nameStemmed"][0]["value"], "automate");
        assert_eq!(search["filter"][0]["nameStemmed"][0]["op"], "MATCHES");
        assert_eq!(search["filter"][1]["description"][0]["value"], "automate");

        let unfiltered = BrowseRequest {
            sort: ModSort::Name,
            ..BrowseRequest::default()
        };
        let body = mods_request_body(&unfiltered);
        assert_eq!(body["variables"]["offset"], json!(0));
        assert_eq!(body["variables"]["sort"][0]["name"]["direction"], "ASC");
        assert_eq!(
            body["variables"]["filter"]["filter"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );

        let relevance = BrowseRequest {
            query: "Input Method Fix".to_owned(),
            sort: ModSort::Relevance,
            ..BrowseRequest::default()
        };
        let body = mods_request_body(&relevance);
        assert_eq!(
            body["variables"]["sort"][0]["relevance"]["direction"],
            "DESC"
        );

        let id_request = BrowseRequest {
            mod_id: Some(3753),
            ..BrowseRequest::default()
        };
        let body = mods_request_body(&id_request);
        let filter = &body["variables"]["filter"];
        assert_eq!(filter["op"], "AND");
        assert_eq!(filter["gameDomainName"][0]["value"], "stardewvalley");
        assert_eq!(filter["gameId"][0]["value"], "1303");
        assert_eq!(filter["modId"][0]["value"], "3753");
        assert_eq!(filter["adultContent"][0]["value"], false);
        assert!(filter.get("filter").is_none());
        assert!(filter.get("nameStemmed").is_none());
    }

    #[test]
    fn search_and_page_counts_are_normalized() {
        assert_eq!(clean_search("  automate   farm  "), "automate farm");
        assert_eq!(clean_search(&"x".repeat(200)).chars().count(), 160);
        assert_eq!(parse_mod_reference("3753"), Some(3753));
        assert_eq!(parse_mod_reference(" #3753 "), Some(3753));
        assert_eq!(parse_mod_reference("0"), None);
        assert_eq!(parse_mod_reference("automate 3753"), None);
        assert_eq!(
            parse_mod_reference("https://example.com/stardewvalley/mods/3753"),
            None
        );
        assert_eq!(
            parse_mod_reference("https://www.nexusmods.com/stardewvalley/mods/not-a-number"),
            None
        );
        assert_eq!(
            parse_mod_reference("https://www.nexusmods.com/stardewvalley/mods/3753"),
            Some(3753)
        );
        assert_eq!(
            parse_mod_reference(
                "https://www.nexusmods.com/stardewvalley/mods/3753?tab=files&file_id=123456"
            ),
            Some(3753)
        );
        assert_eq!(
            parse_mod_reference("nexusmods.com/stardewvalley/mods/1063/"),
            Some(1063)
        );
        assert_eq!(total_pages(0), 1);
        assert_eq!(total_pages(15), 1);
        assert_eq!(total_pages(16), 2);
        assert_eq!(total_pages(30), 2);
        assert_eq!(total_pages(31), 3);
    }

    #[test]
    fn counts_dates_and_cover_urls_are_safe_for_the_ui() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1234), "1,234");
        assert_eq!(format_count(9876543), "9,876,543");
        assert_eq!(
            short_date(Some("2026-12-27T08:30:00Z")).as_deref(),
            Some("2026-12-27")
        );
        assert_eq!(
            short_date(Some("03/15/2026 16:16:41")).as_deref(),
            Some("2026-03-15")
        );
        assert_eq!(short_date(None), None);
        assert!(is_trusted_cover_url(
            "https://images.nexusmods.com/mod-images/1303/t/large/1063.webp"
        ));
        assert!(is_trusted_cover_url(
            "https://staticdelivery.nexusmods.com/mods/1303/images/1063.png"
        ));
        assert!(!is_trusted_cover_url("http://images.nexusmods.com/a.webp"));
        assert!(!is_trusted_cover_url("https://example.com/a.webp"));
        assert!(!is_trusted_cover_url(
            "https://images.nexusmods.com/a b.webp"
        ));
    }

    #[test]
    fn cover_cropping_keeps_the_center_of_wide_and_tall_images() {
        let full = cover_uv(vec2(1600.0, 900.0), COVER_ASPECT);
        assert_close(full.left(), 0.0);
        assert_close(full.right(), 1.0);
        assert_close(full.top(), 0.0);
        assert_close(full.bottom(), 1.0);

        let wide = cover_uv(vec2(1600.0, 400.0), COVER_ASPECT);
        assert_close(wide.left(), 0.277_777_8);
        assert_close(wide.right(), 0.722_222_2);
        assert_close(wide.top(), 0.0);
        assert_close(wide.bottom(), 1.0);

        let tall = cover_uv(vec2(900.0, 1600.0), COVER_ASPECT);
        assert_close(tall.left(), 0.0);
        assert_close(tall.right(), 1.0);
        assert_close(tall.top(), 0.341_796_9);
        assert_close(tall.bottom(), 0.658_203_1);
    }

    #[test]
    fn cover_images_are_decoded_to_texture_pixels() {
        let image = image::RgbaImage::from_pixel(4, 2, image::Rgba([10, 20, 30, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("encode test cover");
        let decoded = decode_cover(&bytes).expect("decode test cover");
        assert_eq!(decoded.resolution(), [4, 2]);
        assert_eq!(&decoded.as_raw()[..4], &[10, 20, 30, 255]);
        assert!(decode_cover(b"not an image").is_err());
    }

    #[test]
    fn grid_geometry_uses_three_two_or_one_column() {
        assert_eq!(grid_columns(900.0), 3);
        assert_eq!(grid_columns(839.0), 3);
        assert_eq!(grid_columns(759.0), 2);
        assert_eq!(grid_columns(511.0), 2);
        assert_eq!(grid_columns(469.0), 1);
        assert_eq!(grid_card_width(839.0, 3), 269.0);
        assert!(grid_card_height(269.0) > grid_card_height(247.0));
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
    fn cached_mod_grid_renders_fifteen_covers_and_controls_without_network() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut state = loaded_state(18, 15);
        let (texts, open_settings) = run_browse_frame(&ctx, &mut state, Some("test-key"));
        for expected in [
            "搜索",
            "搜索名称、描述或 N 网尾号…",
            "分类：全部分类",
            "排序：下载最多",
            "刷新",
            "共 18 个模组 · 第 1 / 2 页 · 每页 15 个",
            "第 1 / 2 页 · 每页 15 个",
            "上一页",
            "下一页",
            "Automate 0",
            "Automate 14",
            "作者 Pathoschild · 游戏玩法",
            "作者 Pathoschild · 模组工具",
            "下载 1,000,000 · 推荐 100",
            "查看 ↗",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing text {expected:?} in {texts:#?}"
            );
        }
        assert!(!texts.iter().any(|text| text == "Automate 15"));
        assert!(!open_settings);
        assert!(!texts.iter().any(|text| text == "Key 设置"));
        assert!(ctx.read_response(Id::unique(SEARCH_INPUT_ID)).is_some());
        assert!(ctx.read_response(Id::unique(SEARCH_BUTTON_ID)).is_some());
        assert!(ctx.read_response(Id::unique(REFRESH_BUTTON_ID)).is_some());
        assert!(ctx.read_response(Id::unique(PREV_PAGE_BUTTON_ID)).is_some());
        assert!(ctx.read_response(Id::unique(NEXT_PAGE_BUTTON_ID)).is_some());
        assert!(ctx.read_response(download_button_id(1000)).is_some());
    }

    #[test]
    fn download_button_opens_the_mod_files_tab() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut state = loaded_state(18, 15);
        let _ = run_browse_frame(&ctx, &mut state, Some("test-key"));
        let target = ctx
            .read_response(download_button_id(1000))
            .expect("download button response")
            .rect
            .center();
        let commands = click_browse_target(&ctx, &mut state, Some("test-key"), target, 1.0);
        let opened: Vec<&str> = commands
            .iter()
            .filter_map(|command| match command {
                OutputCommand::OpenUrl(url) => Some(url.url.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            opened,
            ["https://www.nexusmods.com/stardewvalley/mods/1000?tab=files"]
        );
    }

    #[test]
    fn download_button_text_uses_white_on_the_accent_fill() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut state = loaded_state(18, 15);
        let output = run_browse_output(&ctx, &mut state, Some("test-key"), Vec::new(), 0.0);
        let mut colors = Vec::new();
        for clipped in &output.shapes {
            collect_text_colors(&clipped.shape, "下载", &mut colors);
        }
        output.drop_without_applying_deltas();
        assert!(!colors.is_empty());
        assert!(colors.iter().all(|color| *color == Color32::WHITE));
    }

    #[test]
    fn filtered_empty_grid_offers_to_clear_the_filters() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut state = loaded_state(0, 0);
        state.query_input = "missing".to_owned();
        state.request.query = "missing".to_owned();
        let (texts, _) = run_browse_frame(&ctx, &mut state, Some("test-key"));
        assert!(
            texts
                .iter()
                .any(|text| text == "没有找到符合条件的模组。请尝试更换关键词或分类。")
        );
        assert!(texts.iter().any(|text| text == "清除筛选"));
        assert!(
            ctx.read_response(Id::unique(RESET_FILTERS_BUTTON_ID))
                .is_some()
        );
    }

    #[test]
    fn filter_and_page_actions_reset_or_advance_the_request() {
        let mut state = BrowseState {
            total_count: 60,
            ..BrowseState::default()
        };
        state.query_input = "  automate   farm ".to_owned();
        assert!(!state.handle_action(BrowseAction::SubmitSearch));
        assert_eq!(state.request.query, "automate farm");
        assert_eq!(state.request.sort, ModSort::Relevance);
        assert_eq!(state.request.page, 1);

        state.request.page = 3;
        state.handle_action(BrowseAction::SelectSort(ModSort::Name));
        assert_eq!(state.request.sort, ModSort::Name);
        assert_eq!(state.request.page, 1);

        state.handle_action(BrowseAction::SelectCategory(Some(
            "Gameplay Mechanics".to_owned(),
        )));
        assert_eq!(
            state.request.category.as_deref(),
            Some("Gameplay Mechanics")
        );
        assert_eq!(state.request.page, 1);

        state.handle_action(BrowseAction::NextPage);
        assert_eq!(state.request.page, 2);
        state.handle_action(BrowseAction::NextPage);
        assert_eq!(state.request.page, 3);
        state.handle_action(BrowseAction::PreviousPage);
        assert_eq!(state.request.page, 2);
        state.request.page = 4;
        state.handle_action(BrowseAction::NextPage);
        assert_eq!(state.request.page, 4);

        state.query_input = "  #3753  ".to_owned();
        state.handle_action(BrowseAction::SubmitSearch);
        assert_eq!(state.request.mod_id, Some(3753));
        assert_eq!(state.request.query, "");
        assert_eq!(state.request.category, None);
        assert_eq!(state.request.page, 1);

        state.handle_action(BrowseAction::ResetFilters);
        assert_eq!(state.query_input, "");
        assert_eq!(state.request.query, "");
        assert_eq!(state.request.mod_id, None);
        assert_eq!(state.request.category, None);
        assert_eq!(state.request.sort, ModSort::Name);
        assert_eq!(state.request.page, 1);
    }

    #[test]
    fn new_text_search_uses_relevance_and_clearing_restores_downloads() {
        let mut state = BrowseState {
            query_input: "Input Method Fix".to_owned(),
            ..BrowseState::default()
        };
        state.handle_action(BrowseAction::SubmitSearch);
        assert_eq!(state.request.sort, ModSort::Relevance);

        state.handle_action(BrowseAction::SelectSort(ModSort::Downloads));
        state.handle_action(BrowseAction::SubmitSearch);
        assert_eq!(
            state.request.sort,
            ModSort::Downloads,
            "re-submitting the same query keeps an explicit sort"
        );

        state.query_input = "another query".to_owned();
        state.handle_action(BrowseAction::SubmitSearch);
        assert_eq!(state.request.sort, ModSort::Relevance);

        state.query_input.clear();
        state.handle_action(BrowseAction::SubmitSearch);
        assert_eq!(state.request.sort, ModSort::Downloads);
        assert!(!state.handle_action(BrowseAction::SelectSort(ModSort::Relevance)));

        state.query_input = "Input Method Fix".to_owned();
        state.handle_action(BrowseAction::SubmitSearch);
        state.query_input = "3753".to_owned();
        state.handle_action(BrowseAction::SubmitSearch);
        assert_eq!(state.request.mod_id, Some(3753));
        assert_eq!(state.request.sort, ModSort::Downloads);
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
    fn update_files_query_batches_unique_mod_ids_with_game_scope() {
        let query = update_files_query(&unique_mod_ids(&[239, 541, 239]));
        assert_eq!(query.matches("modFiles(").count(), 2);
        for mod_id in [239, 541] {
            assert!(query.contains(&format!(
                "m{mod_id}: modFiles(modId: \"{mod_id}\", gameId: \"{STARDEW_GAME_ID}\")"
            )));
        }
        assert!(query.contains("fileId version category date"));
        assert!(!query.contains("adultContent"));
    }

    #[test]
    fn update_files_response_parses_file_ids_and_classifies_authentication_errors() {
        let body = json!({
            "data": {
                "m1915": [
                    {"fileId": 10, "version": "2.9.1", "category": "MAIN", "date": 200}
                ],
                "m541": []
            }
        })
        .to_string();
        let files = parse_update_files_json(&body).expect("parse update files");
        assert_eq!(files.len(), 2);
        assert_eq!(
            files["m1915"],
            vec![NexusModFile {
                file_id: 10,
                version: "2.9.1".to_owned(),
                category: "MAIN".to_owned(),
                date: 200,
            }]
        );
        assert!(files["m541"].is_empty());

        let empty = parse_update_files_json(r#"{"data":{}}"#).expect("empty update response");
        assert!(empty.is_empty());

        let failure =
            parse_update_files_json(r#"{"errors":[{"message":"Please provide a valid API Key"}]}"#)
                .expect_err("GraphQL authentication errors must be surfaced");
        assert!(failure.authentication);
        assert!(failure.message.contains("API Key"));

        let missing = parse_update_files_json(r#"{"data":null}"#)
            .expect_err("missing update data must be an error");
        assert!(missing.message.contains("未返回更新文件信息"));
    }

    #[test]
    fn update_version_fetch_posts_file_aliases_and_selects_current_versions() {
        let response_body = json!({
            "data": {
                "m1915": [
                    {"fileId": 10, "version": "2.8.0", "category": "MAIN", "date": 100},
                    {"fileId": 11, "version": "2.9.1", "category": "MAIN", "date": 200},
                    {"fileId": 12, "version": "9.9.9", "category": "OPTIONAL", "date": 300}
                ],
                "m541": [
                    {"fileId": 20, "version": "1.55.0", "category": "MAIN", "date": 50}
                ]
            }
        })
        .to_string();
        let (base_url, server) = spawn_json_server("200 OK", response_body);
        let versions = fetch_nexus_mod_versions_at(
            &format!("{base_url}/graphql"),
            &[1915, 541],
            "test-update-key",
        )
        .expect("fetch update versions");
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].mod_id, 1915);
        assert_eq!(versions[0].version, "2.9.1");

        let request = server.join().expect("join update server");
        let (head, body) = request
            .split_once("\r\n\r\n")
            .expect("split update request");
        let head = head.to_ascii_lowercase();
        assert!(head.starts_with("post /graphql http/1.1"));
        assert!(head.contains("\r\napikey: test-update-key"));
        assert!(head.contains("\r\naccept: application/json"));
        assert!(head.contains("\r\ncontent-type: application/json"));
        let payload: Value = serde_json::from_str(body).expect("parse update request body");
        let query = payload["query"].as_str().expect("update files query");
        assert!(query.contains("m1915: modFiles(modId: \"1915\", gameId: \"1303\")"));
        assert!(query.contains("m541: modFiles(modId: \"541\", gameId: \"1303\")"));
        assert!(payload.get("variables").is_none());
    }

    #[test]
    fn current_file_version_uses_latest_main_or_update_file() {
        let files = vec![
            NexusModFile {
                file_id: 1,
                version: "0.7.1".to_owned(),
                category: "OLD_VERSION".to_owned(),
                date: 100,
            },
            NexusModFile {
                file_id: 2,
                version: "0.7.2".to_owned(),
                category: "MAIN".to_owned(),
                date: 200,
            },
            NexusModFile {
                file_id: 3,
                version: "0.7.3".to_owned(),
                category: "UPDATE".to_owned(),
                date: 300,
            },
            NexusModFile {
                file_id: 4,
                version: "9.9.9".to_owned(),
                category: "OPTIONAL".to_owned(),
                date: 400,
            },
            NexusModFile {
                file_id: 5,
                version: "99.0.0".to_owned(),
                category: "ARCHIVED".to_owned(),
                date: 500,
            },
        ];
        assert_eq!(
            select_current_file_version(&files).as_deref(),
            Some("0.7.3")
        );
    }

    #[test]
    fn current_file_version_falls_back_and_ignores_inactive_files() {
        let optional_only = vec![
            NexusModFile {
                file_id: 1,
                version: "1.0.0".to_owned(),
                category: "OLD_VERSION".to_owned(),
                date: 100,
            },
            NexusModFile {
                file_id: 2,
                version: "1.1.0".to_owned(),
                category: "OPTIONAL".to_owned(),
                date: 200,
            },
            NexusModFile {
                file_id: 3,
                version: "1.2.0".to_owned(),
                category: "MISCELLANEOUS".to_owned(),
                date: 300,
            },
        ];
        assert_eq!(
            select_current_file_version(&optional_only).as_deref(),
            Some("1.2.0")
        );
        let inactive_only = vec![
            NexusModFile {
                file_id: 1,
                version: "1.0.0".to_owned(),
                category: "ARCHIVED".to_owned(),
                date: 100,
            },
            NexusModFile {
                file_id: 2,
                version: "1.1.0".to_owned(),
                category: "REMOVED".to_owned(),
                date: 200,
            },
            NexusModFile {
                file_id: 3,
                version: "1.2.0".to_owned(),
                category: "OLD_VERSION".to_owned(),
                date: 300,
            },
        ];
        assert_eq!(select_current_file_version(&inactive_only), None);
    }

    fn spawn_json_server(
        status: &'static str,
        response_body: String,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let address = listener.local_addr().expect("listener address");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set read timeout");
            let mut data = Vec::new();
            let mut buffer = [0u8; 4096];
            let mut expected = None;
            loop {
                let read = stream.read(&mut buffer).expect("read request");
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
                if expected.is_none()
                    && let Some(header_end) = data
                        .windows(b"\r\n\r\n".len())
                        .position(|window| window == b"\r\n\r\n")
                {
                    let headers = String::from_utf8_lossy(&data[..header_end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let lower = line.to_ascii_lowercase();
                            lower
                                .strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    expected = Some(header_end + 4 + length);
                }
                if expected.is_some_and(|length| data.len() >= length) {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
            stream.flush().expect("flush response");
            String::from_utf8_lossy(&data).into_owned()
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    #[ignore = "requires network access and uses an invalid test key"]
    fn live_invalid_key_is_reported_as_authentication_failure() {
        let failure = fetch_mods(&BrowseRequest::default(), "invalid-test-key")
            .expect_err("invalid key must be rejected");
        assert!(failure.authentication);
        assert!(failure.message.contains("401"));
        assert!(failure.message.contains("API Key"));
    }
}
