use std::{
    collections::HashSet,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use eframe::egui::{
    self, Align, Color32, ColorImage, CornerRadius, CursorIcon, Frame, Id, Label, Layout, Margin,
    Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextWrapMode, TextureHandle,
    TextureOptions, Ui, UiBuilder, pos2, vec2,
};
use image::{DynamicImage, ImageFormat, ImageReader};
use serde::Serialize;

use crate::{
    app::{ButtonKind, action_button, pill_badge, settings_card_frame},
    browse::small_button,
    config, file_dialog, icons,
    mods::{self, ModManager},
    theme,
};

const TOP_BAR_HEIGHT: f32 = 64.0;
const BOTTOM_BAR_HEIGHT: f32 = 68.0;
const MAX_REPLACEMENTS: usize = 32;
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 8192;
const MAX_IMAGE_PIXELS: u64 = 32_000_000;
const DEFAULT_NAME: &str = "我的内容替换";
const DEFAULT_AUTHOR: &str = "LMM 创作者";
const PACK_DESCRIPTION: &str = "使用 LMM 制作工坊创建的 Content Patcher 内容替换模组。";
const CONTENT_PATCHER_ID: &str = "Pathoschild.ContentPatcher";

pub(crate) const WORKSHOP_BACK_BUTTON_ID: &str = "workshop_back_button";
const WORKSHOP_GENERATE_BUTTON_ID: &str = "workshop_generate_button";
const WORKSHOP_ADD_IMAGE_BUTTON_ID: &str = "workshop_add_image_button";
const WORKSHOP_USE_CUSTOM_TARGET_BUTTON_ID: &str = "workshop_use_custom_target";
const WORKSHOP_IMPORT_BUTTON_ID: &str = "workshop_import_button";
const WORKSHOP_OPEN_OUTPUT_BUTTON_ID: &str = "workshop_open_output_button";
const WORKSHOP_SEARCH_INPUT_ID: &str = "workshop_search_input";
const WORKSHOP_NAME_INPUT_ID: &str = "workshop_name_input";
const WORKSHOP_AUTHOR_INPUT_ID: &str = "workshop_author_input";
const WORKSHOP_CUSTOM_TARGET_INPUT_ID: &str = "workshop_custom_target_input";

struct AssetCategory {
    label: &'static str,
    folders: &'static [&'static str],
}

const ASSET_CATEGORIES: &[AssetCategory] = &[
    AssetCategory {
        label: "角色肖像",
        folders: &["Portraits"],
    },
    AssetCategory {
        label: "角色行走图",
        folders: &["Characters"],
    },
    AssetCategory {
        label: "界面图片",
        folders: &["LooseSprites"],
    },
    AssetCategory {
        label: "小游戏",
        folders: &["Minigames"],
    },
    AssetCategory {
        label: "场景与物件",
        folders: &["Buildings", "Animals", "TileSheets", "TerrainFeatures"],
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkshopAsset {
    target: String,
    category: usize,
}

#[derive(Default)]
struct WorkshopCatalog {
    assets: Vec<WorkshopAsset>,
    error: Option<String>,
}

struct WorkshopReplacement {
    target: String,
    source: PathBuf,
    file_name: String,
    width: u32,
    height: u32,
    preview: TextureHandle,
}

#[derive(Debug)]
struct WorkshopNotice {
    text: String,
    color: Color32,
}

#[derive(Debug)]
struct WorkshopOutput {
    folder: PathBuf,
    zip: PathBuf,
    unique_id: String,
    imported: bool,
}

enum WorkshopAction {
    None,
    PickImage(String),
    UseCustomTarget,
    RemoveReplacement(String),
    Generate,
    ImportGenerated,
    OpenOutputFolder,
}

pub(crate) struct WorkshopPage {
    name: String,
    author: String,
    category_index: usize,
    asset_search: String,
    selected_target: Option<String>,
    custom_target: String,
    replacements: Vec<WorkshopReplacement>,
    notice: Option<WorkshopNotice>,
    output: Option<WorkshopOutput>,
    catalog: WorkshopCatalog,
    catalog_source: Option<PathBuf>,
    catalog_loaded: bool,
    next_preview_id: u64,
}

impl Default for WorkshopPage {
    fn default() -> Self {
        let author = env::var("USERNAME")
            .or_else(|_| env::var("USER"))
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_AUTHOR.to_owned());
        Self {
            name: DEFAULT_NAME.to_owned(),
            author,
            category_index: 0,
            asset_search: String::new(),
            selected_target: None,
            custom_target: String::new(),
            replacements: Vec::new(),
            notice: None,
            output: None,
            catalog: WorkshopCatalog::default(),
            catalog_source: None,
            catalog_loaded: false,
            next_preview_id: 1,
        }
    }
}

impl WorkshopPage {
    /// 显示整窗制作工坊；返回 true 表示用户点击了返回按钮。
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        game_dir: Option<&Path>,
        mods: &mut ModManager,
    ) -> bool {
        self.refresh_catalog(game_dir);
        let card_compact = rect.height() < 660.0 || rect.width() < 900.0;
        let top_rect = Rect::from_min_size(rect.min, vec2(rect.width(), TOP_BAR_HEIGHT));
        let bottom_rect = Rect::from_min_size(
            pos2(rect.left(), rect.bottom() - BOTTOM_BAR_HEIGHT),
            vec2(rect.width(), BOTTOM_BAR_HEIGHT),
        );
        let body_rect = Rect::from_min_max(
            pos2(rect.left(), top_rect.bottom()),
            pos2(rect.right(), bottom_rect.top()),
        );
        let side_padding = if rect.width() < 760.0 { 20.0 } else { 32.0 };
        let inner_width = (rect.width() - side_padding * 2.0)
            .clamp(360.0, 1180.0)
            .min(rect.width() - 24.0);
        let content_left = rect.left() + ((rect.width() - inner_width) / 2.0).max(side_padding);

        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::ZERO, theme::CONTENT_BG);
        paint_workshop_background(ui, rect);
        painter.rect_filled(top_rect, CornerRadius::ZERO, theme::CARD_BG);
        painter.rect_filled(bottom_rect, CornerRadius::ZERO, theme::CARD_BG);
        painter.line_segment(
            [
                pos2(rect.left(), top_rect.bottom() - 0.5),
                pos2(rect.right(), top_rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::CARD_BORDER),
        );
        painter.line_segment(
            [
                pos2(rect.left(), bottom_rect.top() + 0.5),
                pos2(rect.right(), bottom_rect.top() + 0.5),
            ],
            Stroke::new(1.0, theme::CARD_BORDER),
        );

        let top_content = Rect::from_min_max(
            pos2(rect.left() + 24.0, top_rect.top()),
            pos2(rect.right() - 24.0, top_rect.bottom()),
        );
        let close_requested = workshop_top_bar(ui, top_content);

        let bottom_content = Rect::from_min_max(
            pos2(content_left, bottom_rect.top()),
            pos2(content_left + inner_width, bottom_rect.bottom()),
        );
        let mut action = WorkshopAction::None;
        let mut identity_changed = false;
        let mut target_action = WorkshopAction::None;
        let can_generate = !self.replacements.is_empty();

        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(body_rect)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                let _ = ScrollArea::vertical()
                    .id_salt("workshop_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let available = ui.available_width();
                        let scroll_padding = if available < 760.0 { 20.0 } else { 32.0 };
                        let scroll_inner = (available - scroll_padding * 2.0)
                            .clamp(360.0, 1180.0)
                            .min(available - 24.0);
                        let left = ((available - scroll_inner) / 2.0).max(scroll_padding);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(left);
                            ui.vertical(|ui| {
                                ui.set_width(scroll_inner);
                                ui.add_space(22.0);
                                ui.label(
                                    RichText::new("把图片变成 Content Patcher 内容包")
                                        .font(theme::bold(26.0))
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    Label::new(
                                        RichText::new(
                                            "选择要替换的游戏素材，再放入你的图片。LMM 会自动写好 manifest.json 和 content.json，并把文件打包成模组。",
                                        )
                                        .font(theme::regular(14.0))
                                        .color(theme::TEXT_SECONDARY),
                                    )
                                    .wrap_mode(TextWrapMode::Wrap),
                                );
                                ui.add_space(14.0);

                                if let Some(notice) = &self.notice {
                                    status_line(ui, &notice.text, notice.color);
                                    ui.add_space(10.0);
                                }

                                let two_columns = scroll_inner >= 980.0;
                                if two_columns {
                                    let gap = 24.0;
                                    let right_width = 400.0;
                                    let left_width = scroll_inner - gap - right_width;
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        ui.vertical(|ui| {
                                            ui.set_width(left_width);
                                            identity_changed = self.identity_card(ui, card_compact);
                                            ui.add_space(16.0);
                                            self.target_picker_card(
                                                ui,
                                                card_compact,
                                                &mut target_action,
                                            );
                                        });
                                        ui.add_space(gap);
                                        ui.vertical(|ui| {
                                            ui.set_width(right_width);
                                            replacements_card(
                                                ui,
                                                &self.replacements,
                                                card_compact,
                                                &mut action,
                                            );
                                            if self.output.is_some() {
                                                ui.add_space(16.0);
                                                output_card(
                                                    ui,
                                                    self.output.as_ref(),
                                                    card_compact,
                                                    &mut action,
                                                );
                                            }
                                            ui.add_space(16.0);
                                            tip_card(ui, card_compact);
                                        });
                                    });
                                } else {
                                    identity_changed = self.identity_card(ui, card_compact);
                                    ui.add_space(16.0);
                                    self.target_picker_card(
                                        ui,
                                        card_compact,
                                        &mut target_action,
                                    );
                                    ui.add_space(16.0);
                                    replacements_card(
                                        ui,
                                        &self.replacements,
                                        card_compact,
                                        &mut action,
                                    );
                                    if self.output.is_some() {
                                        ui.add_space(16.0);
                                        output_card(
                                            ui,
                                            self.output.as_ref(),
                                            card_compact,
                                            &mut action,
                                        );
                                    }
                                    ui.add_space(16.0);
                                    tip_card(ui, card_compact);
                                }
                                ui.add_space(24.0);
                            });
                        });
                    });
            },
        );

        if identity_changed {
            self.output = None;
            self.notice = None;
        }
        if !matches!(target_action, WorkshopAction::None) {
            action = target_action;
        }

        let bottom_summary = if !can_generate {
            "至少添加一个替换项后才能生成模组。".to_owned()
        } else if self.output.as_ref().is_some_and(|output| output.imported) {
            format!("{} 个替换项 · 已加入模组库", self.replacements.len())
        } else if self.output.is_some() {
            format!(
                "{} 个替换项 · 已生成，可加入模组库或打开输出文件夹",
                self.replacements.len()
            )
        } else {
            format!(
                "{} 个替换项 · 生成后会保存 ZIP 和源文件夹",
                self.replacements.len()
            )
        };
        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(bottom_content)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.vertical(|ui| {
                    let display_name = if self.name.trim().is_empty() {
                        "未命名作品"
                    } else {
                        self.name.trim()
                    };
                    ui.label(
                        RichText::new(format!("作品：{display_name}"))
                            .font(theme::bold(14.0))
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(bottom_summary)
                            .font(theme::regular(12.0))
                            .color(theme::TEXT_SECONDARY),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if action_button(
                        ui,
                        Id::unique(WORKSHOP_GENERATE_BUTTON_ID),
                        "生成模组",
                        ButtonKind::Primary,
                        can_generate,
                    ) {
                        action = WorkshopAction::Generate;
                    }
                });
            },
        );

        if !matches!(action, WorkshopAction::None) {
            self.handle_action(ui.ctx(), action, mods);
            ui.ctx().request_repaint();
        }
        close_requested
    }

    fn refresh_catalog(&mut self, game_dir: Option<&Path>) {
        let source = game_dir.map(Path::to_path_buf);
        if self.catalog_loaded && self.catalog_source == source {
            return;
        }
        self.catalog = scan_catalog(game_dir);
        self.catalog_source = source;
        self.catalog_loaded = true;
    }

    fn identity_card(&mut self, ui: &mut Ui, compact: bool) -> bool {
        settings_card_frame(compact)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("第 1 步 · 作品信息")
                        .font(theme::bold(18.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new(
                            "名称和作者会写入 manifest.json；唯一 ID、版本和简介由 LMM 自动生成。",
                        )
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(12.0);
                let mut changed = false;
                ui.columns(2, |columns| {
                    columns[0].label(
                        RichText::new("模组名称")
                            .font(theme::bold(12.5))
                            .color(theme::TEXT_SECONDARY),
                    );
                    columns[0].add_space(5.0);
                    changed |= workshop_text_field(
                        &mut columns[0],
                        Id::unique(WORKSHOP_NAME_INPUT_ID),
                        &mut self.name,
                        "例如：艾比盖尔的新肖像",
                        60,
                    );
                    columns[0].add_space(4.0);
                    columns[0].label(
                        RichText::new("默认使用“我的内容替换”，可以随时修改。")
                            .font(theme::regular(11.5))
                            .color(theme::TEXT_MUTED),
                    );

                    columns[1].label(
                        RichText::new("作者")
                            .font(theme::bold(12.5))
                            .color(theme::TEXT_SECONDARY),
                    );
                    columns[1].add_space(5.0);
                    changed |= workshop_text_field(
                        &mut columns[1],
                        Id::unique(WORKSHOP_AUTHOR_INPUT_ID),
                        &mut self.author,
                        "你的名字或昵称",
                        40,
                    );
                    columns[1].add_space(4.0);
                    columns[1].label(
                        RichText::new("留空时使用“LMM 创作者”。")
                            .font(theme::regular(11.5))
                            .color(theme::TEXT_MUTED),
                    );
                });
                changed
            })
            .inner
    }

    fn target_picker_card(&mut self, ui: &mut Ui, compact: bool, action: &mut WorkshopAction) {
        settings_card_frame(compact).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("第 2 步 · 选择要替换的游戏素材")
                    .font(theme::bold(18.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "按分类找到游戏里的图片素材，选中后添加你自己的图片。支持 PNG、JPG 和 WebP。",
                    )
                    .font(theme::regular(12.5))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            if self.catalog.error.is_none() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "已从当前游戏读取 {} 个可替换的图片素材。",
                        self.catalog.assets.len()
                    ))
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_MUTED),
                );
            }
            ui.add_space(10.0);

            if let Some(error) = &self.catalog.error {
                status_line(ui, error, theme::WARNING);
                ui.add_space(8.0);
            }

            let mut clicked_category = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for (index, category) in ASSET_CATEGORIES.iter().enumerate() {
                    if category_chip(ui, category.label, index == self.category_index) {
                        clicked_category = Some(index);
                    }
                }
            });
            if let Some(index) = clicked_category {
                self.category_index = index;
                self.asset_search.clear();
            }
            ui.add_space(10.0);
            workshop_text_field(
                ui,
                Id::unique(WORKSHOP_SEARCH_INPUT_ID),
                &mut self.asset_search,
                "在当前分类中搜索素材，例如 Abigail、Cursors…",
                80,
            );
            ui.add_space(8.0);

            let category = self.category_index.min(ASSET_CATEGORIES.len() - 1);
            let query = self.asset_search.trim().to_lowercase();
            let filtered: Vec<WorkshopAsset> = self
                .catalog
                .assets
                .iter()
                .filter(|asset| {
                    asset.category == category
                        && (query.is_empty() || asset.target.to_lowercase().contains(&query))
                })
                .cloned()
                .collect();
            if filtered.is_empty() {
                ui.add(
                    Label::new(
                        RichText::new(if self.catalog.error.is_some() {
                            "使用上面的分类或“进阶”中的自定义目标也可以继续。"
                        } else if query.is_empty() {
                            "这个分类中没有找到图片素材。"
                        } else {
                            "没有找到匹配的素材，换个关键词试试。"
                        })
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(8.0);
            } else {
                let mut chosen_target = None;
                let _ = ScrollArea::vertical()
                    .id_salt("workshop_asset_list")
                    .max_height(212.0)
                    .min_scrolled_height(212.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for asset in &filtered {
                            let selected = self
                                .selected_target
                                .as_deref()
                                .is_some_and(|target| target.eq_ignore_ascii_case(&asset.target));
                            if asset_row(ui, asset, selected) {
                                chosen_target = Some(asset.target.clone());
                            }
                        }
                    });
                if let Some(target) = chosen_target {
                    self.selected_target = Some(target);
                }
                ui.add_space(8.0);
            }

            if let Some(target) = &self.selected_target {
                ui.label(
                    RichText::new(format!("当前选择：{target}"))
                        .font(theme::regular(12.5))
                        .color(theme::ACCENT),
                );
                ui.add_space(6.0);
            }
            let selected_target = self.selected_target.clone();
            let replacing = selected_target.as_ref().is_some_and(|target| {
                self.replacements
                    .iter()
                    .any(|item| item.target.eq_ignore_ascii_case(target))
            });
            let add_label = if replacing {
                "更换这张素材的图片"
            } else {
                "选择图片并添加"
            };
            if action_button(
                ui,
                Id::unique(WORKSHOP_ADD_IMAGE_BUTTON_ID),
                add_label,
                ButtonKind::Primary,
                selected_target.is_some(),
            ) && let Some(target) = selected_target
            {
                *action = WorkshopAction::PickImage(target);
            }
            ui.add_space(8.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "请上传完整的同尺寸图片：很多素材是精灵表（例如角色肖像和行走图），不是单张头像。LMM 不会自动缩放图片；JPG/WebP 会转成 PNG 后放进模组。",
                    )
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_MUTED),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(10.0);
            egui::CollapsingHeader::new(
                RichText::new("进阶：手动填写素材名")
                    .font(theme::bold(12.5))
                    .color(theme::TEXT_SECONDARY),
            )
            .id_salt("workshop_custom_target")
            .show(ui, |ui| {
                ui.add(
                    Label::new(
                        RichText::new("找不到时，可填写 Content Patcher 的完整目标名，例如 Portraits/Abigail。")
                            .font(theme::regular(12.0))
                            .color(theme::TEXT_SECONDARY),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(6.0);
                workshop_text_field(
                    ui,
                    Id::unique(WORKSHOP_CUSTOM_TARGET_INPUT_ID),
                    &mut self.custom_target,
                    "例如 Portraits/Abigail",
                    140,
                );
                ui.add_space(6.0);
                if small_button(
                    ui,
                    Id::unique(WORKSHOP_USE_CUSTOM_TARGET_BUTTON_ID),
                    "使用此目标",
                    !self.custom_target.trim().is_empty(),
                ) {
                    *action = WorkshopAction::UseCustomTarget;
                }
            });
        });
    }

    fn add_replacement(
        &mut self,
        ctx: &egui::Context,
        target: String,
        source: &Path,
    ) -> Result<(), String> {
        let target = normalize_target(&target)?;
        let replacing = self
            .replacements
            .iter()
            .any(|item| item.target.eq_ignore_ascii_case(&target));
        if !replacing && self.replacements.len() >= MAX_REPLACEMENTS {
            return Err(format!("一次最多添加 {MAX_REPLACEMENTS} 个替换项。"));
        }
        let (image, width, height) = load_replacement_image(source)?;
        let file_name = source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".to_owned());
        let preview_id = self.next_preview_id;
        self.next_preview_id = self.next_preview_id.saturating_add(1);
        let preview = preview_texture(ctx, &image, preview_id);
        if let Some(existing) = self
            .replacements
            .iter_mut()
            .find(|item| item.target.eq_ignore_ascii_case(&target))
        {
            existing.source = source.to_path_buf();
            existing.file_name = file_name;
            existing.width = width;
            existing.height = height;
            existing.preview = preview;
        } else {
            self.replacements.push(WorkshopReplacement {
                target,
                source: source.to_path_buf(),
                file_name,
                width,
                height,
                preview,
            });
        }
        self.output = None;
        Ok(())
    }

    fn handle_action(
        &mut self,
        ctx: &egui::Context,
        action: WorkshopAction,
        mods: &mut ModManager,
    ) {
        match action {
            WorkshopAction::None => {}
            WorkshopAction::PickImage(target) => {
                let initial = image_picker_initial_dir();
                match file_dialog::pick_image_file(&initial, "选择要加入模组的图片") {
                    Ok(Some(path)) => match self.add_replacement(ctx, target.clone(), &path) {
                        Ok(()) => {
                            self.notice = Some(WorkshopNotice {
                                text: format!("已添加“{target}”的替换图片。"),
                                color: theme::SUCCESS,
                            });
                        }
                        Err(error) => {
                            self.notice = Some(WorkshopNotice {
                                text: format!("无法添加图片：{error}"),
                                color: theme::DANGER,
                            });
                        }
                    },
                    Ok(None) => {}
                    Err(error) => {
                        self.notice = Some(WorkshopNotice {
                            text: format!("无法打开图片选择窗口：{error}"),
                            color: theme::DANGER,
                        });
                    }
                }
            }
            WorkshopAction::UseCustomTarget => match normalize_target(&self.custom_target) {
                Ok(target) => {
                    self.selected_target = Some(target.clone());
                    self.notice = Some(WorkshopNotice {
                        text: format!("已选择自定义素材：{target}"),
                        color: theme::SUCCESS,
                    });
                }
                Err(error) => {
                    self.notice = Some(WorkshopNotice {
                        text: error,
                        color: theme::DANGER,
                    });
                }
            },
            WorkshopAction::RemoveReplacement(target) => {
                self.replacements
                    .retain(|item| !item.target.eq_ignore_ascii_case(&target));
                self.output = None;
                self.notice = None;
            }
            WorkshopAction::Generate => match mods.manager_root() {
                Ok(root) => {
                    let inputs: Vec<PackSource<'_>> = self
                        .replacements
                        .iter()
                        .map(|item| PackSource {
                            target: item.target.as_str(),
                            source: item.source.as_path(),
                        })
                        .collect();
                    match generate_content_pack(&root, &self.name, &self.author, &inputs) {
                        Ok(output) => {
                            self.notice = Some(WorkshopNotice {
                                text: format!(
                                    "已生成 {} 个替换项的 Content Patcher 内容包。",
                                    self.replacements.len()
                                ),
                                color: theme::SUCCESS,
                            });
                            self.output = Some(output);
                        }
                        Err(error) => {
                            self.output = None;
                            self.notice = Some(WorkshopNotice {
                                text: format!("生成失败：{error}"),
                                color: theme::DANGER,
                            });
                        }
                    }
                }
                Err(error) => {
                    self.notice = Some(WorkshopNotice {
                        text: format!("生成失败：{error}"),
                        color: theme::DANGER,
                    });
                }
            },
            WorkshopAction::ImportGenerated => {
                let Some(zip) = self.output.as_ref().map(|output| output.zip.clone()) else {
                    return;
                };
                match mods.import_generated_archive(&zip) {
                    Ok(name) => {
                        if let Some(output) = self.output.as_mut() {
                            output.imported = true;
                        }
                        self.notice = Some(WorkshopNotice {
                            text: format!(
                                "已把“{name}”加入模组库。请先安装并开启 Content Patcher，再打开这个内容包的开关。"
                            ),
                            color: theme::SUCCESS,
                        });
                    }
                    Err(error) => {
                        self.notice = Some(WorkshopNotice {
                            text: format!(
                                "已生成模组，但加入模组库失败：{error}。可以在管理页使用“导入模组”手动选择这个 ZIP。"
                            ),
                            color: theme::DANGER,
                        });
                    }
                }
            }
            WorkshopAction::OpenOutputFolder => {
                let Some(folder) = self.output.as_ref().map(|output| output.folder.clone()) else {
                    return;
                };
                if let Err(error) = mods::open_in_file_manager(&folder) {
                    self.notice = Some(WorkshopNotice {
                        text: format!("无法打开输出文件夹：{error}"),
                        color: theme::DANGER,
                    });
                }
            }
        }
    }
}

fn paint_workshop_background(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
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
}

fn workshop_top_bar(ui: &mut Ui, content_rect: Rect) -> bool {
    let mut close = false;
    let _ = ui.scope_builder(
        UiBuilder::new()
            .max_rect(content_rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            if small_button(ui, Id::unique(WORKSHOP_BACK_BUTTON_ID), "← 返回", true) {
                close = true;
            }
            ui.add_space(12.0);
            paint_workshop_emblem(ui, 36.0);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("制作工坊")
                        .font(theme::bold(22.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Content Patcher 图像替换")
                        .font(theme::regular(11.5))
                        .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    "全程免代码",
                    theme::ACCENT,
                    Color32::from_rgb(240, 238, 255),
                    theme::ACCENT,
                );
                ui.add_space(8.0);
                pill_badge(
                    ui,
                    "Content Patcher 2.0",
                    theme::SUCCESS,
                    Color32::from_rgb(232, 247, 241),
                    Color32::from_rgb(34, 166, 123),
                );
            });
        },
    );
    close
}

fn paint_workshop_emblem(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    let radius = CornerRadius::same((size * 0.29) as u8);
    icons::gradient_round_rect(
        painter,
        rect,
        size * 0.29,
        Color32::from_rgb(137, 122, 252),
        Color32::from_rgb(91, 76, 226),
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 48)),
        StrokeKind::Inside,
    );
    icons::paint_sparkle(
        painter,
        rect.center() + vec2(-size * 0.02, 0.0),
        size * 0.21,
        Color32::WHITE,
    );
    painter.circle_filled(
        rect.center() + vec2(size * 0.25, -size * 0.25),
        size * 0.045,
        theme::MINT,
    );
}

fn replacements_card(
    ui: &mut Ui,
    replacements: &[WorkshopReplacement],
    compact: bool,
    action: &mut WorkshopAction,
) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("作品清单")
                    .font(theme::bold(18.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    &format!("{} 个替换项", replacements.len()),
                    theme::ACCENT,
                    Color32::from_rgb(240, 238, 255),
                    theme::ACCENT,
                );
            });
        });
        ui.add_space(10.0);
        if replacements.is_empty() {
            Frame::new()
                .fill(theme::FIELD_BG)
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("还没有替换项")
                            .font(theme::bold(15.0))
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        Label::new(
                            RichText::new(
                                "在左侧选择一张游戏素材，再选择你的图片。添加至少一个替换项后，就可以生成模组。",
                            )
                            .font(theme::regular(12.5))
                            .color(theme::TEXT_SECONDARY),
                        )
                        .wrap_mode(TextWrapMode::Wrap),
                    );
                });
        } else {
            for (index, replacement) in replacements.iter().enumerate() {
                let resolution = replacement.preview.resolution_vec2();
                let scale = (64.0 / resolution.x).min(64.0 / resolution.y);
                let preview_size = resolution * scale;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        Frame::new()
                            .fill(theme::FIELD_BG)
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::same(4))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Image::from_texture((
                                        replacement.preview.id(),
                                        replacement.preview.resolution_vec2(),
                                    ))
                                    .fit_to_exact_size(preview_size)
                                    .corner_radius(CornerRadius::same(8)),
                                );
                            });
                    });
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.add(
                            Label::new(
                                RichText::new(&replacement.target)
                                    .font(theme::bold(13.0))
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} · {} × {}",
                                replacement.file_name, replacement.width, replacement.height
                            ))
                            .font(theme::regular(11.5))
                            .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if small_button(
                                ui,
                                Id::unique(("workshop_replace", replacement.target.as_str())),
                                "换图",
                                true,
                            ) {
                                *action = WorkshopAction::PickImage(replacement.target.clone());
                            }
                            if small_button(
                                ui,
                                Id::unique(("workshop_remove", replacement.target.as_str())),
                                "移除",
                                true,
                            ) {
                                *action = WorkshopAction::RemoveReplacement(replacement.target.clone());
                            }
                        });
                    });
                });
                if index + 1 < replacements.len() {
                    ui.add_space(12.0);
                }
            }
        }
    });
}

fn output_card(
    ui: &mut Ui,
    output: Option<&WorkshopOutput>,
    compact: bool,
    action: &mut WorkshopAction,
) {
    let Some(output) = output else {
        return;
    };
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("生成结果")
                    .font(theme::bold(18.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill_badge(
                    ui,
                    if output.imported {
                        "已加入模组库"
                    } else {
                        "已生成"
                    },
                    if output.imported {
                        theme::SUCCESS
                    } else {
                        theme::ACCENT
                    },
                    if output.imported {
                        Color32::from_rgb(232, 247, 241)
                    } else {
                        Color32::from_rgb(240, 238, 255)
                    },
                    if output.imported {
                        Color32::from_rgb(34, 166, 123)
                    } else {
                        theme::ACCENT
                    },
                );
            });
        });
        ui.add_space(10.0);
        Frame::new()
            .fill(theme::FIELD_BG)
            .stroke(Stroke::new(1.0, theme::FIELD_BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                output_path_line(ui, "ZIP", &output.zip);
                ui.add_space(5.0);
                output_path_line(ui, "源文件夹", &output.folder);
                ui.add_space(5.0);
                ui.label(
                    RichText::new(format!("唯一 ID：{}", output.unique_id))
                        .font(theme::regular(11.5))
                        .color(theme::TEXT_MUTED),
                );
            });
        ui.add_space(10.0);
        if output.imported {
            ui.add(
                Label::new(
                    RichText::new(
                        "已经加入模组库。先在管理页安装并开启 Content Patcher，再打开这个内容包的开关。",
                    )
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        } else {
            ui.add(
                Label::new(
                    RichText::new("点击“加入模组库”后，它会在管理页以关闭状态出现；也可以直接把 ZIP 分享给别人。")
                        .font(theme::regular(12.0))
                        .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if !output.imported
                && action_button(
                    ui,
                    Id::unique(WORKSHOP_IMPORT_BUTTON_ID),
                    "加入模组库",
                    ButtonKind::Primary,
                    true,
                )
            {
                *action = WorkshopAction::ImportGenerated;
            }
            if small_button(
                ui,
                Id::unique(WORKSHOP_OPEN_OUTPUT_BUTTON_ID),
                "打开输出文件夹",
                true,
            ) {
                *action = WorkshopAction::OpenOutputFolder;
            }
        });
    });
}

fn output_path_line(ui: &mut Ui, label: &str, path: &Path) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [52.0, 20.0],
            Label::new(
                RichText::new(label)
                    .font(theme::bold(11.5))
                    .color(theme::TEXT_MUTED),
            ),
        );
        ui.add(
            Label::new(
                RichText::new(path.display().to_string())
                    .font(theme::regular(11.5))
                    .color(theme::TEXT_PRIMARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn tip_card(ui: &mut Ui, compact: bool) {
    let _ = compact;
    Frame::new()
        .fill(Color32::from_rgb(247, 246, 255))
        .stroke(Stroke::new(1.0, Color32::from_rgb(225, 221, 250)))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("开始之前")
                    .font(theme::bold(16.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(5.0);
            ui.add(
                Label::new(
                    RichText::new("生成的是 Content Patcher 内容包。请先在模组库中安装并启用 Content Patcher，再启用你生成的模组。")
                        .font(theme::regular(12.0))
                        .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(6.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "LMM 会保留原始图片，不会修改游戏目录。这里生成的内容包默认关闭，之后可在管理页打开开关。",
                    )
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        });
}

fn workshop_text_field(
    ui: &mut Ui,
    id: Id,
    value: &mut String,
    hint: &str,
    char_limit: usize,
) -> bool {
    let focused = ui.memory(|memory| memory.has_focus(id));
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
            ui.set_width(ui.available_width());
            ui.add(
                TextEdit::singleline(value)
                    .id(id)
                    .frame(Frame::NONE)
                    .font(theme::regular(13.0))
                    .text_color(theme::TEXT_PRIMARY)
                    .hint_text(
                        RichText::new(hint)
                            .font(theme::regular(13.0))
                            .color(theme::TEXT_MUTED),
                    )
                    .margin(Margin::ZERO)
                    .desired_width(f32::INFINITY)
                    .char_limit(char_limit),
            )
        })
        .inner
        .changed()
}

fn category_chip(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let text_color = if selected {
        Color32::WHITE
    } else {
        theme::TEXT_SECONDARY
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        if selected {
            theme::bold(12.5)
        } else {
            theme::regular(12.5)
        },
        text_color,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 30.0), Sense::hover());
    let response = ui
        .interact(
            rect,
            Id::unique(("workshop_category", label)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(10),
        if selected {
            theme::ACCENT
        } else {
            theme::FIELD_BG
        },
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(
            1.0,
            if selected {
                theme::ACCENT
            } else {
                theme::FIELD_BORDER
            },
        ),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text_color,
    );
    response.clicked()
}

fn asset_row(ui: &mut Ui, asset: &WorkshopAsset, selected: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let response = ui
        .interact(
            rect,
            Id::unique(("workshop_asset", asset.target.as_str())),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(9),
        if selected {
            Color32::from_rgb(247, 246, 255)
        } else {
            theme::FIELD_BG
        },
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(
            1.0,
            if selected {
                Color32::from_rgb(180, 170, 242)
            } else {
                theme::FIELD_BORDER
            },
        ),
        StrokeKind::Inside,
    );
    let dot_center = pos2(rect.left() + 20.0, rect.center().y);
    painter.circle_stroke(dot_center, 7.0, Stroke::new(1.5, theme::ACCENT));
    if selected {
        painter.circle_filled(dot_center, 4.0, theme::ACCENT);
    }
    let name = asset
        .target
        .rsplit_once('/')
        .map_or(asset.target.as_str(), |(_, name)| name);
    painter.text(
        pos2(rect.left() + 38.0, rect.top() + 14.0),
        egui::Align2::LEFT_CENTER,
        name,
        theme::bold(13.0),
        theme::TEXT_PRIMARY,
    );
    painter.text(
        pos2(rect.left() + 38.0, rect.top() + 31.0),
        egui::Align2::LEFT_CENTER,
        &asset.target,
        theme::regular(11.0),
        theme::TEXT_MUTED,
    );
    response.clicked()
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

fn scan_catalog(game_dir: Option<&Path>) -> WorkshopCatalog {
    let Some(game_dir) = game_dir else {
        return WorkshopCatalog {
            assets: Vec::new(),
            error: Some(
                "未找到有效的星露谷游戏目录。请先在设置页确认游戏路径，也可以在“进阶”中手动填写素材名。"
                    .to_owned(),
            ),
        };
    };
    let content = game_dir.join("Content");
    if !content.is_dir() {
        return WorkshopCatalog {
            assets: Vec::new(),
            error: Some(format!(
                "没有找到游戏素材目录：{}。请先确认游戏路径，也可以在“进阶”中手动填写素材名。",
                content.display()
            )),
        };
    }
    let mut assets = Vec::new();
    for (category, spec) in ASSET_CATEGORIES.iter().enumerate() {
        for folder in spec.folders {
            let directory = content.join(folder);
            let Ok(entries) = fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                if !path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("xnb"))
                {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                    continue;
                };
                if looks_like_localized_asset(stem) {
                    continue;
                }
                assets.push(WorkshopAsset {
                    target: format!("{folder}/{stem}"),
                    category,
                });
            }
        }
    }
    assets.sort_by(|left, right| {
        left.target
            .to_lowercase()
            .cmp(&right.target.to_lowercase())
            .then_with(|| left.target.cmp(&right.target))
    });
    if assets.is_empty() {
        WorkshopCatalog {
            assets,
            error: Some(
                "没有在游戏 Content 目录中找到可替换的图片素材。可以在“进阶”中手动填写素材名。"
                    .to_owned(),
            ),
        }
    } else {
        WorkshopCatalog {
            assets,
            error: None,
        }
    }
}

fn looks_like_localized_asset(stem: &str) -> bool {
    let Some((_, suffix)) = stem.rsplit_once('.') else {
        return false;
    };
    let bytes = suffix.as_bytes();
    bytes.len() == 5
        && bytes[2] == b'-'
        && bytes[..2].iter().all(u8::is_ascii_alphabetic)
        && bytes[3..].iter().all(u8::is_ascii_alphabetic)
}

fn normalize_target(raw: &str) -> Result<String, String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return Err("请先选择或填写要替换的素材。".to_owned());
    }
    if normalized.chars().count() > 160 {
        return Err("素材名太长（最多 160 个字符）。".to_owned());
    }
    if normalized.contains("{{") || normalized.contains("}}") {
        return Err("素材名不能包含 Content Patcher 令牌（花括号）。".to_owned());
    }
    if normalized.contains(',') {
        return Err("一次只能填写一个素材名，不能用逗号分隔。".to_owned());
    }
    if normalized.starts_with('/') || normalized.ends_with('/') {
        return Err("素材名不能以斜杠开头或结尾。".to_owned());
    }
    for part in normalized.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains(':')
            || part.contains('\0')
        {
            return Err(
                "素材名无效：请使用类似 Portraits/Abigail 的格式，不能包含 .. 或盘符。".to_owned(),
            );
        }
    }
    Ok(normalized)
}

fn inspect_image(path: &Path) -> Result<(ImageFormat, u32, u32), String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("无法读取图片 {}：{error}", path.display()))?;
    if !metadata.is_file() {
        return Err("选择的图片不是文件。".to_owned());
    }
    if metadata.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "图片文件超过 {} MB 上限。",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    let reader = ImageReader::open(path)
        .map_err(|error| format!("无法打开图片：{error}"))?
        .with_guessed_format()
        .map_err(|error| format!("无法识别图片格式：{error}"))?;
    let format = reader
        .format()
        .ok_or_else(|| "无法识别图片格式，请使用 PNG、JPG 或 WebP。".to_owned())?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err("只支持 PNG、JPG、JPEG 和 WebP 图片。".to_owned());
    }
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| format!("无法读取图片尺寸：{error}"))?;
    if width == 0 || height == 0 {
        return Err("图片尺寸不能为 0。".to_owned());
    }
    if width > MAX_IMAGE_EDGE
        || height > MAX_IMAGE_EDGE
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(format!(
            "图片尺寸过大（{width} × {height}），请使用边长不超过 {MAX_IMAGE_EDGE} 像素的图片。"
        ));
    }
    Ok((format, width, height))
}

fn load_replacement_image(path: &Path) -> Result<(DynamicImage, u32, u32), String> {
    let (_, width, height) = inspect_image(path)?;
    let image = image::open(path).map_err(|error| format!("无法解码图片：{error}"))?;
    Ok((image, width, height))
}

fn preview_texture(ctx: &egui::Context, image: &DynamicImage, id: u64) -> TextureHandle {
    let thumbnail = image.thumbnail(180, 180).to_rgba8();
    let color_image = ColorImage::from_rgba_unmultiplied(
        [thumbnail.width() as usize, thumbnail.height() as usize],
        thumbnail.as_raw(),
    );
    ctx.load_texture(
        format!("workshop-preview-{id}"),
        color_image,
        TextureOptions::LINEAR,
    )
}

fn image_picker_initial_dir() -> PathBuf {
    if let Some(home) = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
    {
        let pictures = home.join("Pictures");
        if pictures.is_dir() {
            return pictures;
        }
        if home.is_dir() {
            return home;
        }
    }
    config::manager_directory().unwrap_or_default()
}

fn next_creator_token() -> String {
    static NEXT_CREATOR: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let counter = NEXT_CREATOR.fetch_add(1, Ordering::Relaxed);
    let value = (u64::from(std::process::id()).rotate_left(17)) ^ nanos ^ counter.rotate_left(33);
    format!("{value:012x}")
}

fn sanitize_mod_folder_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .take(48)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches([' ', '.']);
    if cleaned.is_empty() {
        "content-pack".to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn asset_output_name(index: usize, target: &str) -> String {
    let name = target.rsplit_once('/').map_or(target, |(_, name)| name);
    let mut slug = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 36 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "image" } else { slug };
    format!("assets/{:02}-{slug}.png", index + 1)
}

struct PackSource<'a> {
    target: &'a str,
    source: &'a Path,
}

#[derive(Serialize)]
struct PackManifest<'a> {
    #[serde(rename = "Name")]
    name: &'a str,
    #[serde(rename = "Author")]
    author: &'a str,
    #[serde(rename = "Version")]
    version: &'a str,
    #[serde(rename = "Description")]
    description: &'a str,
    #[serde(rename = "UniqueID")]
    unique_id: &'a str,
    #[serde(rename = "UpdateKeys")]
    update_keys: [&'a str; 0],
    #[serde(rename = "ContentPackFor")]
    content_pack_for: PackFor<'a>,
}

#[derive(Serialize)]
struct PackFor<'a> {
    #[serde(rename = "UniqueID")]
    unique_id: &'a str,
}

#[derive(Serialize)]
struct PackContent {
    #[serde(rename = "Format")]
    format: &'static str,
    #[serde(rename = "Changes")]
    changes: Vec<PackChange>,
}

#[derive(Serialize)]
struct PackChange {
    #[serde(rename = "Action")]
    action: &'static str,
    #[serde(rename = "Target")]
    target: String,
    #[serde(rename = "FromFile")]
    from_file: String,
}

fn generate_content_pack(
    manager_root: &Path,
    name: &str,
    author: &str,
    replacements: &[PackSource<'_>],
) -> Result<WorkshopOutput, String> {
    if replacements.is_empty() {
        return Err("至少添加一个替换项才能生成模组。".to_owned());
    }
    let name = if name.trim().is_empty() {
        DEFAULT_NAME
    } else {
        name.trim()
    };
    let author = if author.trim().is_empty() {
        DEFAULT_AUTHOR
    } else {
        author.trim()
    };
    let mut seen_targets = HashSet::new();
    let mut normalized = Vec::with_capacity(replacements.len());
    for replacement in replacements {
        let target = normalize_target(replacement.target)?;
        if !seen_targets.insert(target.to_ascii_lowercase()) {
            return Err(format!("同一个素材“{target}”被添加了多次，请删除重复项。"));
        }
        normalized.push((target, replacement.source));
    }

    let creations = manager_root.join("Creations");
    fs::create_dir_all(&creations)
        .map_err(|error| format!("无法创建输出目录 {}：{error}", creations.display()))?;
    let token = next_creator_token();
    let folder_name = format!("{}-{}", sanitize_mod_folder_name(name), &token[..8]);
    let folder = creations.join(&folder_name);
    let zip_path = creations.join(format!("{folder_name}.zip"));
    if folder.exists() || zip_path.exists() {
        return Err("生成的输出路径已经存在，请重试。".to_owned());
    }
    let unique_id = format!("LMM.Creator.{token}");

    let result = (|| -> Result<(), String> {
        fs::create_dir_all(folder.join("assets"))
            .map_err(|error| format!("无法创建内容包目录：{error}"))?;
        let mut changes = Vec::with_capacity(normalized.len());
        for (index, (target, source)) in normalized.iter().enumerate() {
            let from_file = asset_output_name(index, target);
            let destination = folder.join(&from_file);
            let (format, _, _) = inspect_image(source)?;
            if format == ImageFormat::Png {
                fs::copy(source, &destination)
                    .map_err(|error| format!("无法复制图片 {}：{error}", source.display()))?;
            } else {
                let image = image::open(source)
                    .map_err(|error| format!("无法解码图片 {}：{error}", source.display()))?;
                image
                    .save_with_format(&destination, ImageFormat::Png)
                    .map_err(|error| format!("无法转换图片 {}：{error}", source.display()))?;
            }
            changes.push(PackChange {
                action: "Load",
                target: target.clone(),
                from_file,
            });
        }
        let manifest = PackManifest {
            name,
            author,
            version: "1.0.0",
            description: PACK_DESCRIPTION,
            unique_id: &unique_id,
            update_keys: [],
            content_pack_for: PackFor {
                unique_id: CONTENT_PATCHER_ID,
            },
        };
        let mut manifest_text = serde_json::to_string_pretty(&manifest)
            .map_err(|error| format!("无法生成 manifest.json：{error}"))?;
        manifest_text.push('\n');
        fs::write(folder.join("manifest.json"), manifest_text)
            .map_err(|error| format!("无法写入 manifest.json：{error}"))?;
        let content = PackContent {
            format: "2.0.0",
            changes,
        };
        let mut content_text = serde_json::to_string_pretty(&content)
            .map_err(|error| format!("无法生成 content.json：{error}"))?;
        content_text.push('\n');
        fs::write(folder.join("content.json"), content_text)
            .map_err(|error| format!("无法写入 content.json：{error}"))?;
        write_pack_zip(&folder, &folder_name, &zip_path)
    })();

    if let Err(error) = result {
        let _ = fs::remove_dir_all(&folder);
        let _ = fs::remove_file(&zip_path);
        return Err(error);
    }
    Ok(WorkshopOutput {
        folder,
        zip: zip_path,
        unique_id,
        imported: false,
    })
}

fn write_pack_zip(folder: &Path, folder_name: &str, destination: &Path) -> Result<(), String> {
    let file =
        fs::File::create(destination).map_err(|error| format!("无法创建模组 ZIP：{error}"))?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut files = vec![
        PathBuf::from("manifest.json"),
        PathBuf::from("content.json"),
    ];
    let assets_dir = folder.join("assets");
    let entries =
        fs::read_dir(&assets_dir).map_err(|error| format!("无法读取输出素材目录：{error}"))?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|file_type| file_type.is_file()) {
            files.push(PathBuf::from("assets").join(entry.file_name()));
        }
    }
    files.sort();
    for relative in files {
        let data = fs::read(folder.join(&relative))
            .map_err(|error| format!("无法读取输出文件 {}：{error}", relative.display()))?;
        let mut entry_name = format!("{folder_name}/");
        entry_name.push_str(&relative.to_string_lossy().replace('\\', "/"));
        writer
            .start_file(entry_name, options)
            .map_err(|error| format!("无法写入模组 ZIP：{error}"))?;
        writer
            .write_all(&data)
            .map_err(|error| format!("无法写入模组 ZIP：{error}"))?;
    }
    writer
        .finish()
        .map_err(|error| format!("无法完成模组 ZIP：{error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = env::temp_dir().join(format!(
                "lmm-workshop-test-{}-{label}-{}",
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

    fn write_test_image(path: &Path, width: u32, height: u32, format: ImageFormat) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create image parent");
        }
        image::RgbImage::from_pixel(width, height, image::Rgb([120, 80, 200]))
            .save_with_format(path, format)
            .expect("save test image");
    }

    #[test]
    fn catalog_scans_game_images_and_skips_localized_assets() {
        let temp = TempDir::new("catalog");
        let game = temp.0.join("game");
        let content = game.join("Content");
        for relative in [
            "Portraits/Abigail.xnb",
            "Characters/Abigail.xnb",
            "LooseSprites/Billboard.xnb",
            "LooseSprites/Billboard.de-DE.xnb",
            "Minigames/TitleButtons.xnb",
            "Buildings/Plank Cabin.xnb",
            "Data/Objects.xnb",
        ] {
            let path = content.join(relative);
            fs::create_dir_all(path.parent().expect("asset parent")).expect("create asset parent");
            fs::write(path, b"placeholder").expect("write asset placeholder");
        }
        let catalog = scan_catalog(Some(&game));
        assert!(catalog.error.is_none());
        let targets: Vec<&str> = catalog
            .assets
            .iter()
            .map(|asset| asset.target.as_str())
            .collect();
        for expected in [
            "Portraits/Abigail",
            "Characters/Abigail",
            "LooseSprites/Billboard",
            "Minigames/TitleButtons",
            "Buildings/Plank Cabin",
        ] {
            assert!(targets.contains(&expected), "missing {expected}");
        }
        assert!(!targets.iter().any(|target| target.contains("de-DE")));
        assert!(!targets.iter().any(|target| target.starts_with("Data/")));
        let portrait = catalog
            .assets
            .iter()
            .find(|asset| asset.target == "Portraits/Abigail")
            .expect("portrait asset");
        assert_eq!(portrait.category, 0);
        assert_eq!(ASSET_CATEGORIES[portrait.category].label, "角色肖像");
        assert!(scan_catalog(None).error.is_some());
        assert!(
            scan_catalog(Some(&temp.0.join("missing-game")))
                .error
                .is_some()
        );
    }

    #[test]
    fn generates_content_patcher_pack_with_load_patches_and_zip() {
        let temp = TempDir::new("generate");
        let manager_root = temp.0.join("LMManager");
        let portrait = temp.0.join("图片").join("abigail.png");
        let billboard = temp.0.join("图片").join("billboard.jpg");
        write_test_image(&portrait, 64, 64, ImageFormat::Png);
        write_test_image(&billboard, 12, 7, ImageFormat::Jpeg);
        let output = generate_content_pack(
            &manager_root,
            "  艾比盖尔的新肖像  ",
            "  测试作者  ",
            &[
                PackSource {
                    target: "Portraits/Abigail",
                    source: &portrait,
                },
                PackSource {
                    target: "LooseSprites/Billboard",
                    source: &billboard,
                },
            ],
        )
        .expect("generate pack");
        assert!(output.unique_id.starts_with("LMM.Creator."));
        assert!(output.folder.is_dir());
        assert!(output.zip.is_file());
        assert!(output.folder.starts_with(manager_root.join("Creations")));
        assert!(!output.imported);

        let manifest: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(output.folder.join("manifest.json")).expect("read manifest"),
        )
        .expect("parse manifest");
        assert_eq!(manifest["Name"], "艾比盖尔的新肖像");
        assert_eq!(manifest["Author"], "测试作者");
        assert_eq!(manifest["Version"], "1.0.0");
        assert_eq!(manifest["UniqueID"], output.unique_id);
        assert_eq!(
            manifest["ContentPackFor"]["UniqueID"],
            "Pathoschild.ContentPatcher"
        );
        assert!(
            manifest["Description"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );

        let content: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(output.folder.join("content.json")).expect("read content"),
        )
        .expect("parse content");
        assert_eq!(content["Format"], "2.0.0");
        let changes = content["Changes"].as_array().expect("changes");
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0]["Action"], "Load");
        assert_eq!(changes[0]["Target"], "Portraits/Abigail");
        assert_eq!(changes[0]["FromFile"], "assets/01-abigail.png");
        assert_eq!(changes[1]["Action"], "Load");
        assert_eq!(changes[1]["Target"], "LooseSprites/Billboard");
        let converted = output
            .folder
            .join(changes[1]["FromFile"].as_str().expect("from file"));
        assert_eq!(
            converted
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("png")
        );
        let decoded = image::open(&converted).expect("decode converted png");
        assert_eq!((decoded.width(), decoded.height()), (12, 7));
        assert!(portrait.is_file(), "original image remains");
        assert!(billboard.is_file(), "original image remains");

        let folder_name = output
            .folder
            .file_name()
            .expect("folder name")
            .to_string_lossy()
            .into_owned();
        let mut archive =
            zip::ZipArchive::new(fs::File::open(&output.zip).expect("open zip")).expect("read zip");
        let names: Vec<String> = (0..archive.len())
            .map(|index| {
                archive
                    .by_index(index)
                    .expect("zip entry")
                    .name()
                    .expect("entry name")
                    .into_owned()
            })
            .collect();
        for expected in [
            format!("{folder_name}/manifest.json"),
            format!("{folder_name}/content.json"),
            format!("{folder_name}/assets/01-abigail.png"),
            format!("{folder_name}/assets/02-billboard.png"),
        ] {
            assert!(names.contains(&expected), "missing zip entry {expected}");
        }

        let mut manager = ModManager::from_root(manager_root);
        let imported = manager
            .import_generated_archive(&output.zip)
            .expect("import generated pack");
        assert_eq!(imported, "艾比盖尔的新肖像");
        assert_eq!(manager.package_count().expect("package count"), 1);
        let options = manager
            .backup_package_options()
            .expect("backup package options");
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].name, "艾比盖尔的新肖像");
    }

    #[test]
    fn generation_rejects_bad_targets_duplicates_and_unreadable_images() {
        let temp = TempDir::new("invalid");
        let manager_root = temp.0.join("LMManager");
        let image = temp.0.join("portrait.png");
        write_test_image(&image, 16, 16, ImageFormat::Png);

        let error = generate_content_pack(&manager_root, "测试", "作者", &[])
            .expect_err("empty pack must fail");
        assert!(error.contains("至少添加一个替换项"));
        let error = generate_content_pack(
            &manager_root,
            "测试",
            "作者",
            &[
                PackSource {
                    target: "Portraits/Abigail",
                    source: &image,
                },
                PackSource {
                    target: "portraits/abigail",
                    source: &image,
                },
            ],
        )
        .expect_err("duplicate targets must fail");
        assert!(error.contains("同一个素材"));
        let error = generate_content_pack(
            &manager_root,
            "测试",
            "作者",
            &[PackSource {
                target: "Portraits/../Evil",
                source: &image,
            }],
        )
        .expect_err("unsafe target must fail");
        assert!(error.contains("素材名无效"));
        assert!(!manager_root.join("Creations").exists());

        let broken = temp.0.join("broken.png");
        fs::write(&broken, b"not a png").expect("write broken image");
        let error = generate_content_pack(
            &manager_root,
            "测试",
            "作者",
            &[PackSource {
                target: "Portraits/Abigail",
                source: &broken,
            }],
        )
        .expect_err("broken image must fail");
        assert!(error.contains("图片") || error.contains("格式"));
        let leftovers =
            fs::read_dir(manager_root.join("Creations")).map_or(0, |entries| entries.count());
        assert_eq!(
            leftovers, 0,
            "failed generation must not leave a partial pack"
        );
        assert_eq!(
            normalize_target("Portraits\\Abigail").expect("normalized target"),
            "Portraits/Abigail"
        );
        assert!(normalize_target("Portraits/Abigail,Portraits/Abby").is_err());
        assert!(normalize_target("Portraits/{{Target}}").is_err());
    }

    #[test]
    fn adding_an_image_validates_and_updates_the_same_target() {
        let temp = TempDir::new("add-image");
        let first = temp.0.join("first.png");
        let second = temp.0.join("second.png");
        let broken = temp.0.join("broken.png");
        write_test_image(&first, 64, 64, ImageFormat::Png);
        write_test_image(&second, 12, 8, ImageFormat::Png);
        fs::write(&broken, b"not an image").expect("write broken image");
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut page = WorkshopPage::default();

        page.add_replacement(&ctx, "Portraits/Abigail".to_owned(), &first)
            .expect("add first image");
        assert_eq!(page.replacements.len(), 1);
        assert_eq!(
            (page.replacements[0].width, page.replacements[0].height),
            (64, 64)
        );
        page.add_replacement(&ctx, "portraits/abigail".to_owned(), &second)
            .expect("update same target");
        assert_eq!(page.replacements.len(), 1);
        assert_eq!(page.replacements[0].target, "Portraits/Abigail");
        assert_eq!(page.replacements[0].source, second);
        assert_eq!(
            (page.replacements[0].width, page.replacements[0].height),
            (12, 8)
        );
        assert!(page.output.is_none());
        assert!(
            page.add_replacement(&ctx, "Portraits/../Bad".to_owned(), &first)
                .is_err()
        );
        assert!(
            page.add_replacement(&ctx, "Portraits/Abigail".to_owned(), &broken)
                .is_err()
        );
        assert_eq!(page.replacements.len(), 1);
        assert_eq!(page.replacements[0].source, second);
    }

    #[test]
    fn workshop_ui_shows_replacements_and_generated_output() {
        let temp = TempDir::new("ui");
        let manager_root = temp.0.join("LMManager");
        let image = temp.0.join("portrait.png");
        write_test_image(&image, 20, 10, ImageFormat::Png);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut page = WorkshopPage {
            name: "界面测试".to_owned(),
            author: "测试者".to_owned(),
            selected_target: Some("Portraits/Abigail".to_owned()),
            ..WorkshopPage::default()
        };
        page.add_replacement(&ctx, "Portraits/Abigail".to_owned(), &image)
            .expect("add replacement");
        let mut mods = ModManager::from_root(manager_root);
        page.handle_action(&ctx, WorkshopAction::Generate, &mut mods);
        assert!(page.output.is_some(), "generation should produce output");

        let texts = run_workshop_frame(&ctx, &mut page, &mut mods);
        for expected in [
            "制作工坊",
            "作品清单",
            "Portraits/Abigail",
            "生成结果",
            "加入模组库",
            "打开输出文件夹",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        assert!(texts.iter().any(|text| text.contains("1 个替换项")));
        assert!(texts.iter().any(|text| text == "已生成"));

        page.handle_action(&ctx, WorkshopAction::ImportGenerated, &mut mods);
        assert!(page.output.as_ref().is_some_and(|output| output.imported));
        let texts = run_workshop_frame(&ctx, &mut page, &mut mods);
        assert!(texts.iter().any(|text| text == "已加入模组库"));
        assert_eq!(mods.package_count().expect("package count"), 1);
    }

    fn run_workshop_frame(
        ctx: &egui::Context,
        page: &mut WorkshopPage,
        mods: &mut ModManager,
    ) -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1120.0, 1000.0))),
            time: Some(0.0),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    page.show(ui, rect, None, mods);
                });
        });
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
}
