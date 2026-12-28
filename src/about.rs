use std::path::Path;

use eframe::egui::{
    Align, Color32, CornerRadius, Frame, Id, Label, Layout, Margin, OpenUrl, Rect, RichText,
    ScrollArea, Sense, Shadow, Stroke, StrokeKind, TextWrapMode, Ui, UiBuilder, pos2, vec2,
};

use crate::{
    app::{pill_badge, settings_card_frame},
    browse::{link_label, small_button},
    config,
    icons::{self, NavIcon},
    mods, theme,
};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const OPEN_DATA_FOLDER_BUTTON_ID: &str = "about_open_data_folder";
const SMAPI_URL: &str = "https://smapi.io/";
const NEXUS_URL: &str = "https://www.nexusmods.com/stardewvalley";

#[derive(Default)]
pub(crate) struct AboutPage {
    notice: Option<AboutNotice>,
}

struct AboutNotice {
    text: String,
    color: Color32,
}

struct AboutFeature {
    title: &'static str,
    description: &'static str,
    icon: NavIcon,
    color: Color32,
    tile: Color32,
}

impl AboutPage {
    pub(crate) fn show(&mut self, ui: &mut Ui, rect: Rect) {
        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 24.0 } else { 40.0 };
        let top_padding = if compact { 24.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0)
            .clamp(360.0, 820.0)
            .min(rect.width() - 24.0);
        let container = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top() + top_padding),
            vec2(width, rect.height() - top_padding - 18.0),
        );
        let data_dir = config::manager_directory();
        let mut open_data_folder = false;

        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(container)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                paint_about_background(ui, rect);
                ui.set_width(width);
                let _ = ScrollArea::vertical()
                    .id_salt("about_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("关于")
                                .font(theme::bold(30.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("了解 LMM，以及它把数据放在哪里。")
                                .font(theme::regular(14.0))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(if compact { 14.0 } else { 20.0 });

                        if let Some(notice) = &self.notice {
                            status_line(ui, &notice.text, notice.color);
                            ui.add_space(10.0);
                        }

                        hero_card(ui, compact);
                        ui.add_space(16.0);
                        features_card(ui, compact);
                        ui.add_space(16.0);
                        data_card(ui, data_dir.as_deref(), compact, &mut open_data_folder);
                        ui.add_space(16.0);
                        credits_card(ui, compact);
                        ui.add_space(18.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "LMM {APP_VERSION} · 为星露谷模组而生的本地管理器"
                                ))
                                .font(theme::regular(12.0))
                                .color(theme::TEXT_MUTED),
                            );
                        });
                        ui.add_space(if compact { 10.0 } else { 18.0 });
                    });
            },
        );

        if open_data_folder {
            match config::ensure_manager_dir() {
                Ok(directory) => match mods::open_in_file_manager(&directory) {
                    Ok(()) => self.notice = None,
                    Err(error) => {
                        self.notice = Some(AboutNotice {
                            text: format!("无法打开 LMManager 文件夹：{error}"),
                            color: theme::DANGER,
                        });
                    }
                },
                Err(error) => {
                    self.notice = Some(AboutNotice {
                        text: format!("无法打开 LMManager 文件夹：{error}"),
                        color: theme::DANGER,
                    });
                }
            }
            ui.ctx().request_repaint();
        }
    }
}

fn paint_about_background(ui: &Ui, rect: Rect) {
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

fn hero_card(ui: &mut Ui, compact: bool) {
    Frame::new()
        .fill(Color32::from_rgb(247, 246, 255))
        .stroke(Stroke::new(1.0, Color32::from_rgb(225, 221, 250)))
        .corner_radius(CornerRadius::same(24))
        .inner_margin(Margin::same(if compact { 22 } else { 28 }))
        .shadow(Shadow {
            offset: [0, 16],
            blur: 40,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(72, 57, 190, 16),
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                about_logo(ui, if compact { 56.0 } else { 66.0 });
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("LMM")
                                .font(theme::bold(34.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(2.0);
                        pill_badge(
                            ui,
                            &format!("v{APP_VERSION}"),
                            theme::ACCENT,
                            Color32::from_rgb(234, 231, 255),
                            theme::ACCENT,
                        );
                    });
                    ui.add_space(1.0);
                    ui.label(
                        RichText::new("星露谷模组管理器")
                            .font(theme::regular(15.0))
                            .color(theme::TEXT_SECONDARY),
                    );
                });
            });
            ui.add_space(if compact { 14.0 } else { 18.0 });
            ui.add(
                Label::new(
                    RichText::new(
                        "一个专注于星露谷模组管理的本地桌面工具。把模组库、下载、汉化、备份和设置收进同一个窗口，让模组清楚、可控。",
                    )
                    .font(theme::regular(14.0))
                    .color(theme::TEXT_PRIMARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                pill_badge(
                    ui,
                    "纯 Rust 构建",
                    theme::ACCENT,
                    Color32::from_rgb(234, 231, 255),
                    theme::ACCENT,
                );
                pill_badge(
                    ui,
                    "本地优先",
                    theme::SUCCESS,
                    Color32::from_rgb(232, 247, 241),
                    Color32::from_rgb(34, 166, 123),
                );
                pill_badge(
                    ui,
                    "无 WebView",
                    Color32::from_rgb(92, 102, 128),
                    Color32::from_rgb(237, 240, 247),
                    Color32::from_rgb(146, 156, 177),
                );
            });
        });
}

fn about_logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    let radius = CornerRadius::same((size * 0.29) as u8);
    painter.add(
        Shadow {
            offset: [0, 10],
            blur: 24,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(85, 70, 222, 64),
        }
        .as_shape(rect, radius),
    );
    icons::gradient_round_rect(
        painter,
        rect,
        size * 0.29,
        Color32::from_rgb(137, 122, 252),
        Color32::from_rgb(86, 70, 220),
    );
    painter.circle_filled(
        rect.left_top() + vec2(size * 0.34, size * 0.34),
        size * 0.21,
        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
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

fn features_card(ui: &mut Ui, compact: bool) {
    let features = [
        AboutFeature {
            title: "模组库管理",
            description: "导入本地或下载的模组包，检查 Nexus 更新，并用开关控制是否部署到游戏。",
            icon: NavIcon::Manage,
            color: theme::ACCENT,
            tile: Color32::from_rgb(240, 238, 255),
        },
        AboutFeature {
            title: "下载与导入",
            description: "接收 nxm:// 链接，把文件下载到 Downloads 后导入；新版可原地更新已有模组。",
            icon: NavIcon::Download,
            color: Color32::from_rgb(58, 111, 210),
            tile: Color32::from_rgb(234, 242, 255),
        },
        AboutFeature {
            title: "备份与恢复",
            description: "选择要导出的模组；恢复时按 UniqueID 跳过冲突，不覆盖现有内容。",
            icon: NavIcon::Backup,
            color: theme::SUCCESS,
            tile: Color32::from_rgb(232, 247, 241),
        },
        AboutFeature {
            title: "AI 汉化",
            description: "发送完整的原文和现有译文，补全缺失、改进已有译文，并支持重新汉化。",
            icon: NavIcon::Localize,
            color: theme::WARNING,
            tile: Color32::from_rgb(255, 243, 224),
        },
    ];

    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("能做什么")
                .font(theme::bold(18.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("从导入到游玩，把模组管理的常用步骤放在一起。")
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(14.0);

        let columns: usize = if ui.available_width() >= 620.0 { 2 } else { 1 };
        let gap = 22.0;
        let item_width =
            ((ui.available_width() - gap * (columns as f32 - 1.0)) / columns as f32).floor();
        for (row_index, row) in features.chunks(columns).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for feature in row {
                    feature_item(ui, feature, item_width);
                }
            });
            if (row_index + 1) * columns < features.len() {
                ui.add_space(12.0);
            }
        }
    });
}

fn feature_item(ui: &mut Ui, feature: &AboutFeature, width: f32) {
    ui.allocate_ui_with_layout(vec2(width, 78.0), Layout::left_to_right(Align::Min), |ui| {
        let (tile, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(tile, CornerRadius::same(11), feature.tile);
        icons::paint_nav_icon(painter, feature.icon, tile.center(), feature.color, false);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(feature.title)
                    .font(theme::bold(14.5))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(2.0);
            ui.add(
                Label::new(
                    RichText::new(feature.description)
                        .font(theme::regular(12.0))
                        .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        });
    });
}

fn data_card(ui: &mut Ui, data_dir: Option<&Path>, compact: bool, open_requested: &mut bool) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("数据留在本机")
                        .font(theme::bold(18.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("LMM 不需要账号，也没有遥测。")
                        .font(theme::regular(12.5))
                        .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_button(
                    ui,
                    Id::unique(OPEN_DATA_FOLDER_BUTTON_ID),
                    "打开数据文件夹",
                    data_dir.is_some(),
                ) {
                    *open_requested = true;
                }
            });
        });
        ui.add_space(12.0);
        Frame::new()
            .fill(theme::FIELD_BG)
            .stroke(Stroke::new(1.0, theme::FIELD_BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (icon_rect, _) =
                        ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    let painter = ui.painter();
                    painter.rect_filled(
                        icon_rect,
                        CornerRadius::same(8),
                        Color32::from_rgb(240, 238, 255),
                    );
                    icons::paint_folder_icon(painter, icon_rect.center(), theme::ACCENT);
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("LMManager 数据目录")
                                .font(theme::regular(12.0))
                                .color(theme::TEXT_MUTED),
                        );
                        ui.add(
                            Label::new(
                                RichText::new(
                                    data_dir
                                        .map(|path| path.display().to_string())
                                        .unwrap_or_else(|| "无法定位文档文件夹".to_owned()),
                                )
                                .font(theme::regular(13.0))
                                .color(theme::TEXT_PRIMARY),
                            )
                            .wrap_mode(TextWrapMode::Wrap),
                        );
                    });
                });
            });
        ui.add_space(10.0);
        ui.add(
            Label::new(
                RichText::new(
                    "模组库、下载、备份、设置和手动游戏路径都保存在这里。Nexus 与 AI 的 API Key 仅保存在本机；只有你主动使用联网功能时，LMM 才会访问对应服务。",
                )
                .font(theme::regular(12.0))
                .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn credits_card(ui: &mut Ui, compact: bool) {
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("制作与技术")
                .font(theme::bold(18.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.add_space(10.0);
        info_row(ui, "版本", &format!("v{APP_VERSION}"));
        info_row(ui, "程序", "Rust · eframe / egui（OpenGL）");
        info_row(ui, "字体", system_font_label());
        info_row(ui, "程序许可", "MIT");
        ui.add_space(8.0);
        let (divider, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter()
            .rect_filled(divider, CornerRadius::same(0), theme::DIVIDER);
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 6.0);
            ui.label(
                RichText::new("相关链接")
                    .font(theme::bold(12.5))
                    .color(theme::TEXT_SECONDARY),
            );
            if link_label(ui, "SMAPI 官网 ↗", theme::ACCENT) {
                ui.ctx().open_url(OpenUrl::new_tab(SMAPI_URL));
            }
            if link_label(ui, "Nexus Mods ↗", theme::ACCENT) {
                ui.ctx().open_url(OpenUrl::new_tab(NEXUS_URL));
            }
        });
        ui.add_space(8.0);
        ui.add(
            Label::new(
                RichText::new(
                    "感谢 SMAPI、Nexus Mods 和星露谷社区，让模组的创作与分享一直充满活力。",
                )
                .font(theme::regular(12.0))
                .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn info_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [62.0, 20.0],
            Label::new(
                RichText::new(label)
                    .font(theme::regular(12.5))
                    .color(theme::TEXT_MUTED),
            ),
        );
        ui.add(
            Label::new(
                RichText::new(value)
                    .font(theme::regular(13.0))
                    .color(theme::TEXT_PRIMARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
    });
    ui.add_space(6.0);
}

fn system_font_label() -> &'static str {
    if cfg!(target_os = "windows") {
        "系统字体（Windows 优先 Microsoft YaHei）"
    } else if cfg!(target_os = "macos") {
        "系统字体（macOS 优先 PingFang SC）"
    } else {
        "系统字体（需系统自带中文字体）"
    }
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
