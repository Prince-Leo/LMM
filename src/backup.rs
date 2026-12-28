use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Frame, Id, Label, Layout, Margin, Painter,
    Pos2, Rect, RichText, ScrollArea, Shape, Stroke, StrokeKind, TextWrapMode, Ui, UiBuilder, pos2,
    vec2,
};

use crate::{
    app::{ButtonKind, action_button, pill_badge, settings_card_frame},
    browse::small_button,
    icons::{self, NavIcon},
    mods::{self, BackupExportReport, BackupImportReport, BackupPackageOption, ModManager},
    theme,
};

const BACKUP_DIR_NAME: &str = "Backups";
const EXPORT_BUTTON_ID: &str = "backup_export_button";
const IMPORT_PICK_BUTTON_ID: &str = "backup_import_pick_button";
const OPEN_FOLDER_BUTTON_ID: &str = "backup_open_folder_button";
const SELECT_ALL_BUTTON_ID: &str = "backup_select_all_button";
const CLEAR_SELECTION_BUTTON_ID: &str = "backup_clear_selection_button";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackupJobKind {
    Export,
    Import,
}

impl BackupJobKind {
    fn busy_label(self) -> &'static str {
        match self {
            Self::Export => "正在导出模组库并生成压缩包…",
            Self::Import => "正在检查并导入备份压缩包…",
        }
    }

    fn failure_label(self) -> &'static str {
        match self {
            Self::Export => "导出失败",
            Self::Import => "导入失败",
        }
    }
}

enum BackupOutcome {
    Export(BackupExportReport),
    Import(BackupImportReport),
}

struct BackupJob {
    kind: BackupJobKind,
    receiver: Receiver<Result<BackupOutcome, String>>,
}

#[derive(Debug, Clone)]
struct BackupNotice {
    text: String,
    color: Color32,
}

#[derive(Debug, Clone)]
struct BackupFileInfo {
    path: PathBuf,
    file_name: String,
    size: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BackupAction {
    None,
    Export,
    ImportPicked,
    ImportFile(PathBuf),
    OpenFolder,
    ToggleSelection(u64),
    SelectAll,
    ClearSelection,
}

#[derive(Default)]
pub(crate) struct BackupManager {
    job: Option<BackupJob>,
    notice: Option<BackupNotice>,
    last_import: Option<BackupImportReport>,
    selected_ids: HashSet<u64>,
    known_ids: HashSet<u64>,
}

impl BackupManager {
    pub(crate) fn pump(&mut self, ctx: &egui::Context, mods: &mut ModManager) {
        let Some(job) = self.job.as_ref() else {
            return;
        };
        let finished = match job.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                None
            }
            Err(TryRecvError::Disconnected) => Some(Err("备份任务意外中断，请重试。".to_owned())),
        };
        let Some(result) = finished else {
            return;
        };
        let job = self.job.take().expect("backup job exists");
        self.finish_job(job.kind, result, mods);
        ctx.request_repaint();
    }

    fn finish_job(
        &mut self,
        kind: BackupJobKind,
        result: Result<BackupOutcome, String>,
        mods: &mut ModManager,
    ) {
        match (kind, result) {
            (BackupJobKind::Export, Ok(BackupOutcome::Export(report))) => {
                let file_name = report
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| report.path.display().to_string());
                self.notice = Some(BackupNotice {
                    text: format!(
                        "已导出 {} 个模组包（{} 个文件，{}）：{}",
                        report.package_count,
                        report.file_count,
                        mods::format_bytes(report.bytes),
                        file_name
                    ),
                    color: theme::SUCCESS,
                });
                self.last_import = None;
            }
            (BackupJobKind::Import, Ok(BackupOutcome::Import(report))) => {
                mods.reload_library();
                let (text, color) = if report.skipped > 0 {
                    if report.imported > 0 {
                        (
                            format!(
                                "已检查 {} 个备份包：导入 {} 个，跳过 {} 个与现有模组冲突的备份包；导入的开关默认关闭。",
                                report.total, report.imported, report.skipped
                            ),
                            theme::WARNING,
                        )
                    } else {
                        (
                            format!(
                                "已检查 {} 个备份包，没有导入新模组：其中 {} 个与现有模组冲突。",
                                report.total, report.skipped
                            ),
                            theme::WARNING,
                        )
                    }
                } else {
                    (
                        format!(
                            "已导入 {} 个模组包，开关默认关闭；可在“管理”页打开需要的模组。",
                            report.imported
                        ),
                        theme::SUCCESS,
                    )
                };
                self.notice = Some(BackupNotice { text, color });
                self.last_import = (!report.conflicts.is_empty()).then_some(report);
            }
            (_, Err(error)) => {
                self.notice = Some(BackupNotice {
                    text: format!("{}：{error}", kind.failure_label()),
                    color: theme::DANGER,
                });
                self.last_import = None;
            }
            _ => {
                self.notice = Some(BackupNotice {
                    text: "备份任务返回了意外结果。".to_owned(),
                    color: theme::DANGER,
                });
                self.last_import = None;
            }
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, rect: Rect, mods: &mut ModManager) {
        self.pump(ui.ctx(), mods);
        let compact = rect.height() < 660.0 || rect.width() < 720.0;
        let side_padding = if rect.width() < 620.0 { 24.0 } else { 40.0 };
        let top_padding = if compact { 24.0 } else { 40.0 };
        let width = (rect.width() - side_padding * 2.0)
            .clamp(360.0, 760.0)
            .min(rect.width() - 24.0);
        let container = Rect::from_min_size(
            pos2(rect.center().x - width / 2.0, rect.top() + top_padding),
            vec2(width, rect.height() - top_padding - 18.0),
        );
        let root = mods.manager_root();
        let root_error = root.as_ref().err().cloned();
        let package_options = if root.is_ok() {
            mods.backup_package_options().ok()
        } else {
            None
        };
        if let Some(options) = &package_options {
            self.sync_export_selection(options);
        }
        let package_count = package_options.as_ref().map(Vec::len);
        let selected_count = package_options.as_ref().map_or(0, |options| {
            options
                .iter()
                .filter(|option| self.selected_ids.contains(&option.id))
                .count()
        });
        let all_selected = package_count.is_some_and(|count| count == selected_count);
        let export_label = if all_selected {
            "导出模组库".to_owned()
        } else {
            format!("导出已选（{selected_count}）")
        };
        let backup_dir = root.as_ref().ok().map(|root| root.join(BACKUP_DIR_NAME));
        let backup_listing = backup_dir
            .as_deref()
            .map(list_backup_files)
            .unwrap_or_else(|| Ok(Vec::new()));
        let busy = self.job.is_some();
        let job_caption = self.job.as_ref().map(|job| job.kind.busy_label());
        let mut action = BackupAction::None;

        let _ = ui.scope_builder(
            UiBuilder::new()
                .max_rect(container)
                .layout(Layout::top_down(Align::LEFT)),
            |ui| {
                paint_backup_background(ui, rect);
                ui.set_width(width);
                let _ = ScrollArea::vertical()
                    .id_salt("backup_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("备份")
                                .font(theme::bold(30.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("导出模组库，或从备份压缩包恢复。")
                                .font(theme::regular(14.0))
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(if compact { 14.0 } else { 20.0 });

                        if let Some(notice) = &self.notice {
                            status_line(ui, &notice.text, notice.color);
                            ui.add_space(12.0);
                        }
                        if let Some(error) = &root_error {
                            status_line(ui, error, theme::DANGER);
                            ui.add_space(12.0);
                        }
                        if let Some(caption) = job_caption {
                            status_line(ui, caption, theme::ACCENT);
                            ui.add_space(12.0);
                        }

                        settings_card_frame(compact).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(vec2(42.0, 42.0), egui::Sense::hover());
                                let painter = ui.painter();
                                painter.rect_filled(
                                    icon_rect,
                                    CornerRadius::same(12),
                                    Color32::from_rgb(240, 238, 255),
                                );
                                icons::paint_nav_icon(
                                    painter,
                                    NavIcon::Backup,
                                    icon_rect.center(),
                                    theme::ACCENT,
                                    false,
                                );
                                ui.add_space(2.0);
                                ui.vertical(|ui| {
                                    ui.add_space(1.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("模组库压缩包")
                                                .font(theme::bold(18.0))
                                                .color(theme::TEXT_PRIMARY),
                                        );
                                        if let Some(count) = package_count {
                                            pill_badge(
                                                ui,
                                                &format!("{count} 个模组包"),
                                                theme::ACCENT,
                                                Color32::from_rgb(240, 238, 255),
                                                theme::ACCENT,
                                            );
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(
                                                "导出选中的模组包，或把备份压缩包恢复进模组库。",
                                            )
                                            .font(theme::regular(12.5))
                                            .color(theme::TEXT_SECONDARY),
                                        )
                                        .wrap_mode(TextWrapMode::Wrap),
                                    );
                                });
                            });

                            ui.add_space(if compact { 12.0 } else { 16.0 });
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "备份包含选中的模组包及其配置、缓存和已生成的中文翻译文件；不包含 Downloads、SMAPI 安装器、Nexus/AI 配置、游戏存档或游戏 Mods 中的目录联接。",
                                    )
                                    .font(theme::regular(13.0))
                                    .color(theme::TEXT_SECONDARY),
                                )
                                .wrap_mode(TextWrapMode::Wrap),
                            );
                            ui.add_space(6.0);
                            ui.add(
                                Label::new(
                                    RichText::new(
                                        "导入会按组件 UniqueID 检查现有模组冲突，冲突的包会跳过且不覆盖现有内容。非冲突模组会分配新编号，开关默认关闭，不会自动部署到游戏。",
                                    )
                                    .font(theme::regular(13.0))
                                    .color(theme::TEXT_SECONDARY),
                                )
                                .wrap_mode(TextWrapMode::Wrap),
                            );
                            if package_count == Some(0) {
                                ui.add_space(7.0);
                                ui.add(
                                    Label::new(
                                        RichText::new("模组库为空，请先导入模组后再导出。")
                                            .font(theme::regular(12.5))
                                            .color(theme::WARNING),
                                    )
                                    .wrap_mode(TextWrapMode::Wrap),
                                );
                            }
                            ui.add_space(if compact { 12.0 } else { 16.0 });
                            let can_export = !busy && selected_count > 0;
                            let can_import = !busy && root_error.is_none();
                            ui.allocate_ui_with_layout(
                                vec2(ui.available_width(), 42.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    if action_button(
                                        ui,
                                        Id::unique(IMPORT_PICK_BUTTON_ID),
                                        "导入压缩包…",
                                        ButtonKind::Secondary,
                                        can_import,
                                    ) {
                                        action = BackupAction::ImportPicked;
                                    }
                                    if action_button(
                                        ui,
                                        Id::unique(EXPORT_BUTTON_ID),
                                        &export_label,
                                        ButtonKind::Primary,
                                        can_export,
                                    ) {
                                        action = BackupAction::Export;
                                    }
                                },
                            );
                        });

                        if let Some(options) = &package_options
                            && !options.is_empty()
                        {
                            ui.add_space(14.0);
                            selection_card(
                                ui,
                                options,
                                &self.selected_ids,
                                compact,
                                &mut action,
                            );
                        }

                        if let Some(report) = &self.last_import
                            && !report.conflicts.is_empty()
                        {
                            ui.add_space(14.0);
                            conflict_card(ui, report);
                        }

                        ui.add_space(16.0);
                        settings_card_frame(compact).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("备份文件夹")
                                            .font(theme::bold(18.0))
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    if let Ok(files) = &backup_listing {
                                        ui.label(
                                            RichText::new(format!("共 {} 个备份压缩包", files.len()))
                                                .font(theme::regular(12.5))
                                                .color(theme::TEXT_SECONDARY),
                                        );
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if small_button(
                                        ui,
                                        Id::unique(OPEN_FOLDER_BUTTON_ID),
                                        "打开备份文件夹",
                                        backup_dir.is_some(),
                                    ) {
                                        action = BackupAction::OpenFolder;
                                    }
                                });
                            });
                            if let Some(dir) = &backup_dir {
                                ui.add_space(8.0);
                                ui.add(
                                    Label::new(
                                        RichText::new(dir.display().to_string())
                                            .font(theme::regular(12.5))
                                            .color(theme::TEXT_MUTED),
                                    )
                                    .wrap_mode(TextWrapMode::Wrap),
                                );
                            }
                            ui.add_space(10.0);
                            match &backup_listing {
                                Ok(files) if files.is_empty() => {
                                    ui.add(
                                        Label::new(
                                            RichText::new(
                                                "备份文件夹中还没有压缩包。点击“导出模组库”或“导出已选”后会保存为带时间的新压缩包；也可以把其他 LMM 模组库备份压缩包放到这里，再点击“导入”。",
                                            )
                                            .font(theme::regular(13.0))
                                            .color(theme::TEXT_SECONDARY),
                                        )
                                        .wrap_mode(TextWrapMode::Wrap),
                                    );
                                }
                                Ok(files) => {
                                    for (index, file) in files.iter().enumerate() {
                                        if index > 0 {
                                            ui.add_space(9.0);
                                        }
                                        backup_file_row(ui, file, busy, &mut action);
                                    }
                                }
                                Err(error) => {
                                    status_line(ui, error, theme::DANGER);
                                }
                            }
                        });
                        ui.add_space(if compact { 10.0 } else { 18.0 });
                    });
            },
        );

        match action {
            BackupAction::Export => {
                if let (Some(root), Some(dir)) = (root.as_ref().ok(), backup_dir.as_ref()) {
                    self.start_export(root.clone(), dir.clone(), self.selected_ids.clone());
                }
            }
            BackupAction::ImportPicked => {
                if let (Some(root), Some(dir)) = (root.as_ref().ok(), backup_dir.as_ref()) {
                    match pick_backup_archive(dir) {
                        Ok(Some(path)) => self.start_import(root.clone(), path),
                        Ok(None) => {}
                        Err(error) => {
                            self.notice = Some(BackupNotice {
                                text: error,
                                color: theme::DANGER,
                            });
                        }
                    }
                }
            }
            BackupAction::ImportFile(path) => {
                if let Ok(root) = root.as_ref() {
                    self.start_import(root.clone(), path);
                }
            }
            BackupAction::OpenFolder => {
                if let Some(dir) = backup_dir.as_ref() {
                    if let Err(error) = fs::create_dir_all(dir) {
                        self.notice = Some(BackupNotice {
                            text: format!("无法创建备份文件夹：{error}"),
                            color: theme::DANGER,
                        });
                    } else if let Err(error) = mods::open_in_file_manager(dir) {
                        self.notice = Some(BackupNotice {
                            text: format!("无法打开备份文件夹：{error}"),
                            color: theme::DANGER,
                        });
                    }
                }
            }
            BackupAction::ToggleSelection(id) => {
                if !self.selected_ids.remove(&id) {
                    self.selected_ids.insert(id);
                }
            }
            BackupAction::SelectAll => {
                self.selected_ids = self.known_ids.clone();
            }
            BackupAction::ClearSelection => {
                self.selected_ids.clear();
            }
            BackupAction::None => {}
        }
    }

    fn sync_export_selection(&mut self, options: &[BackupPackageOption]) {
        let available: HashSet<u64> = options.iter().map(|option| option.id).collect();
        for id in &available {
            if !self.known_ids.contains(id) {
                self.selected_ids.insert(*id);
            }
        }
        self.selected_ids.retain(|id| available.contains(id));
        self.known_ids = available;
    }

    fn start_export(&mut self, root: PathBuf, backup_dir: PathBuf, selected_ids: HashSet<u64>) {
        if self.job.is_some() {
            return;
        }
        if selected_ids.is_empty() {
            self.notice = Some(BackupNotice {
                text: "请至少选择一个要导出的模组。".to_owned(),
                color: theme::WARNING,
            });
            return;
        }
        if let Err(error) = fs::create_dir_all(&backup_dir) {
            self.notice = Some(BackupNotice {
                text: format!("无法创建备份文件夹：{error}"),
                color: theme::DANGER,
            });
            return;
        }
        let destination = unique_backup_path(&backup_dir, SystemTime::now());
        let (sender, receiver) = mpsc::channel();
        self.job = Some(BackupJob {
            kind: BackupJobKind::Export,
            receiver,
        });
        self.notice = None;
        self.last_import = None;
        thread::spawn(move || {
            let result = mods::export_library_backup_selected(&root, &destination, &selected_ids)
                .map(BackupOutcome::Export);
            let _ = sender.send(result);
        });
    }

    fn start_import(&mut self, root: PathBuf, archive: PathBuf) {
        if self.job.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.job = Some(BackupJob {
            kind: BackupJobKind::Import,
            receiver,
        });
        self.notice = None;
        self.last_import = None;
        thread::spawn(move || {
            let result = mods::import_library_backup(&root, &archive).map(BackupOutcome::Import);
            let _ = sender.send(result);
        });
    }
}

fn paint_backup_background(ui: &Ui, rect: Rect) {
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
}

fn status_line(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (dot_rect, _) = ui.allocate_exact_size(vec2(10.0, 18.0), egui::Sense::hover());
        ui.painter()
            .circle_filled(pos2(dot_rect.left() + 4.0, dot_rect.center().y), 3.0, color);
        ui.add(
            Label::new(RichText::new(text).font(theme::regular(13.0)).color(color))
                .wrap_mode(TextWrapMode::Wrap),
        );
    });
}

fn selection_card(
    ui: &mut Ui,
    options: &[BackupPackageOption],
    selected_ids: &HashSet<u64>,
    compact: bool,
    action: &mut BackupAction,
) {
    let selected_count = options
        .iter()
        .filter(|option| selected_ids.contains(&option.id))
        .count();
    settings_card_frame(compact).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("选择要导出的模组")
                    .font(theme::bold(17.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(format!(
                    "已选择 {selected_count} / {} 个模组包",
                    options.len()
                ))
                .font(theme::regular(12.5))
                .color(theme::TEXT_SECONDARY),
            );
        });
        ui.add_space(5.0);
        ui.add(
            Label::new(
                RichText::new("勾选要包含在导出压缩包中的模组。只影响导出内容，不影响导入、开关状态或游戏目录。")
                    .font(theme::regular(12.5))
                    .color(theme::TEXT_SECONDARY),
            )
            .wrap_mode(TextWrapMode::Wrap),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if small_button(
                ui,
                Id::unique(SELECT_ALL_BUTTON_ID),
                "全选",
                selected_count < options.len(),
            ) {
                *action = BackupAction::SelectAll;
            }
            if small_button(
                ui,
                Id::unique(CLEAR_SELECTION_BUTTON_ID),
                "取消全选",
                selected_count > 0,
            ) {
                *action = BackupAction::ClearSelection;
            }
        });
        ui.add_space(8.0);
        let columns: usize = if ui.available_width() >= 600.0 { 2 } else { 1 };
        let gap = 8.0;
        let item_width = ((ui.available_width() - gap * columns.saturating_sub(1) as f32)
            / columns as f32)
            .floor()
            .max(180.0);
        for row in options.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for option in row {
                    backup_selection_row(
                        ui,
                        option,
                        item_width,
                        selected_ids.contains(&option.id),
                        action,
                    );
                }
            });
            ui.add_space(6.0);
        }
    });
}

fn backup_selection_row(
    ui: &mut Ui,
    option: &BackupPackageOption,
    width: f32,
    selected: bool,
    action: &mut BackupAction,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 48.0), egui::Sense::hover());
    let response = ui.interact(
        rect,
        Id::unique(("backup_select", option.id)),
        egui::Sense::click(),
    );
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let clicked = response.clicked();
    let hovered = response.hovered();
    let _ = response.on_hover_text(format!(
        "{}（v{}，{}）",
        option.name, option.version, option.author
    ));
    let painter = ui.painter();
    let fill = if selected {
        Color32::from_rgb(247, 246, 255)
    } else {
        theme::mix(
            theme::FIELD_BG,
            Color32::from_rgb(241, 243, 249),
            if hovered { 1.0 } else { 0.0 },
        )
    };
    let border = if selected {
        Color32::from_rgb(180, 170, 242)
    } else {
        theme::mix(
            theme::FIELD_BORDER,
            Color32::from_rgb(198, 205, 224),
            if hovered { 1.0 } else { 0.0 },
        )
    };
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let check_rect = Rect::from_min_size(
        pos2(rect.left() + 10.0, rect.center().y - 9.0),
        vec2(18.0, 18.0),
    );
    if selected {
        painter.rect_filled(check_rect, CornerRadius::same(5), theme::ACCENT);
        painter.add(Shape::line(
            vec![
                pos2(check_rect.left() + 4.2, check_rect.center().y + 0.3),
                pos2(check_rect.left() + 7.7, check_rect.bottom() - 5.0),
                pos2(check_rect.right() - 4.0, check_rect.top() + 4.5),
            ],
            Stroke::new(2.0, Color32::WHITE),
        ));
    } else {
        painter.rect_filled(check_rect, CornerRadius::same(5), theme::CARD_BG);
        painter.rect_stroke(
            check_rect,
            CornerRadius::same(5),
            Stroke::new(1.0, Color32::from_rgb(203, 209, 225)),
            StrokeKind::Inside,
        );
    }
    let text_x = check_rect.right() + 9.0;
    let max_width = (rect.right() - 8.0 - text_x).max(40.0);
    let mut meta_parts = Vec::new();
    if !option.version.trim().is_empty() {
        meta_parts.push(format!("v{}", option.version.trim()));
    }
    if !option.author.trim().is_empty() {
        meta_parts.push(option.author.trim().to_owned());
    }
    let meta = meta_parts.join(" · ");
    let name_top = if meta.is_empty() {
        rect.center().y - 9.0
    } else {
        rect.top() + 7.0
    };
    paint_backup_text(
        painter,
        pos2(text_x, name_top),
        &option.name,
        theme::bold(13.5),
        theme::TEXT_PRIMARY,
        max_width,
    );
    if !meta.is_empty() {
        paint_backup_text(
            painter,
            pos2(text_x, rect.top() + 27.0),
            &meta,
            theme::regular(11.5),
            theme::TEXT_MUTED,
            max_width,
        );
    }
    if clicked {
        *action = BackupAction::ToggleSelection(option.id);
    }
}

fn paint_backup_text(
    painter: &Painter,
    top_left: Pos2,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_width: f32,
) {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::text::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    let galley = painter.layout_job(job);
    painter.galley(top_left, galley, color);
}

fn conflict_card(ui: &mut Ui, report: &BackupImportReport) {
    Frame::new()
        .fill(Color32::from_rgb(255, 248, 235))
        .stroke(Stroke::new(1.0, Color32::from_rgb(247, 224, 184)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("以下模组与现有模组冲突，已跳过")
                    .font(theme::bold(15.0))
                    .color(Color32::from_rgb(143, 88, 17)),
            );
            ui.add_space(5.0);
            for conflict in &report.conflicts {
                ui.add(
                    Label::new(
                        RichText::new(format!("• {}：{}", conflict.name, conflict.reason))
                            .font(theme::regular(13.0))
                            .color(Color32::from_rgb(143, 88, 17)),
                    )
                    .wrap_mode(TextWrapMode::Wrap),
                );
                ui.add_space(4.0);
            }
            ui.add(
                Label::new(
                    RichText::new(
                        "这些模组在模组库中的现有版本没有被改动；其他没有冲突的备份包已导入，开关默认关闭。",
                    )
                    .font(theme::regular(12.5))
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
        });
}

fn backup_file_row(ui: &mut Ui, file: &BackupFileInfo, busy: bool, action: &mut BackupAction) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.add(
                Label::new(
                    RichText::new(&file.file_name)
                        .font(theme::bold(13.5))
                        .color(theme::TEXT_PRIMARY),
                )
                .wrap_mode(TextWrapMode::Wrap),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(mods::format_bytes(file.size))
                    .font(theme::regular(12.0))
                    .color(theme::TEXT_MUTED),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if small_button(
                ui,
                Id::unique(("backup_import_file", file.file_name.as_str())),
                "导入",
                !busy,
            ) {
                *action = BackupAction::ImportFile(file.path.clone());
            }
        });
    });
}

fn list_backup_files(directory: &Path) -> Result<Vec<BackupFileInfo>, String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("无法读取备份文件夹：{error}")),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取备份文件夹：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法检查备份文件：{error}"))?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            continue;
        }
        let metadata =
            fs::metadata(&path).map_err(|error| format!("无法读取备份文件信息：{error}"))?;
        files.push(BackupFileInfo {
            file_name: entry.file_name().to_string_lossy().into_owned(),
            size: metadata.len(),
            modified: metadata.modified().ok(),
            path,
        });
    }
    files.sort_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| right.file_name.cmp(&left.file_name))
    });
    Ok(files)
}

fn unique_backup_path(directory: &Path, now: SystemTime) -> PathBuf {
    let base = format!("LMM-ModLibrary-Backup-{}", utc_timestamp(now));
    let mut index = 1usize;
    loop {
        let name = if index == 1 {
            format!("{base}.zip")
        } else {
            format!("{base}-{index}.zip")
        };
        let path = directory.join(name);
        if !path.exists() {
            return path;
        }
        index += 1;
    }
}

fn utc_timestamp(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let days = (seconds / 86_400) as i64;
    let seconds_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60
    )
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

#[cfg(target_os = "windows")]
fn pick_backup_archive(initial_dir: &Path) -> Result<Option<PathBuf>, String> {
    use std::{
        ffi::OsString,
        mem::size_of,
        os::windows::ffi::{OsStrExt, OsStringExt},
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let mut file_buffer = vec![0u16; 32_768];
    let filter: Vec<u16> = "LMM 模组库备份 (*.zip)\0*.zip\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "选择 LMM 模组库备份压缩包"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let initial: Vec<u16> = initial_dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        // SAFETY: GetForegroundWindow returns the current foreground window handle or null.
        hwndOwner: unsafe { GetForegroundWindow() },
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file_buffer.as_mut_ptr(),
        nMaxFile: file_buffer.len() as u32,
        lpstrInitialDir: initial.as_ptr(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: All pointers in `dialog` reference buffers that outlive this call.
    let accepted = unsafe { GetOpenFileNameW(&mut dialog) };
    if accepted == 0 {
        return Ok(None);
    }
    let length = file_buffer
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(file_buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(
        &file_buffer[..length],
    ))))
}

#[cfg(not(target_os = "windows"))]
fn pick_backup_archive(_initial_dir: &Path) -> Result<Option<PathBuf>, String> {
    Err("当前平台请将备份压缩包放入备份文件夹，然后点击列表中的“导入”。".to_owned())
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        thread,
        time::{Duration, Instant},
    };

    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    use super::*;

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "lmm-backup-test-{}-{label}-{}",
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

    fn write_demo_library(root: &Path) {
        let module = root.join("Mods").join("1").join("DemoMod");
        fs::create_dir_all(module.join("empty")).expect("create demo library");
        fs::write(module.join("config.json"), "test-config").expect("write demo config");
        let store = serde_json::json!({
            "version": 1,
            "next_id": 2,
            "packages": [{
                "id": 1,
                "name": "Demo Mod",
                "version": "1.0.0",
                "author": "Test Author",
                "source_archive": "Demo Mod-1.0.0.zip",
                "enabled": false,
                "components": [{
                    "relative_dir": "DemoMod",
                    "name": "Demo Mod",
                    "version": "1.0.0",
                    "author": "Test Author",
                    "unique_id": "Example.DemoMod"
                }]
            }]
        });
        fs::write(
            root.join("mods.json"),
            serde_json::to_vec_pretty(&store).expect("serialize mod store"),
        )
        .expect("write mod store");
    }

    fn add_second_demo_mod(root: &Path) {
        let module = root.join("Mods").join("2").join("SecondMod");
        fs::create_dir_all(&module).expect("create second demo module");
        fs::write(module.join("config.json"), "second-config").expect("write second config");
        let store_path = root.join("mods.json");
        let mut store: serde_json::Value =
            serde_json::from_slice(&fs::read(&store_path).expect("read mod store"))
                .expect("parse mod store");
        store["next_id"] = serde_json::json!(3);
        store["packages"]
            .as_array_mut()
            .expect("store packages")
            .push(serde_json::json!({
                "id": 2,
                "name": "Second Mod",
                "version": "2.0.0",
                "author": "Second Author",
                "source_archive": "Second Mod-2.0.0.zip",
                "enabled": false,
                "components": [{
                    "relative_dir": "SecondMod",
                    "name": "Second Mod",
                    "version": "2.0.0",
                    "author": "Second Author",
                    "unique_id": "Example.SecondMod"
                }]
            }));
        fs::write(
            &store_path,
            serde_json::to_vec_pretty(&store).expect("serialize mod store"),
        )
        .expect("write mod store");
    }

    fn run_backup_frame(
        ctx: &egui::Context,
        manager: &mut BackupManager,
        mods: &mut ModManager,
        events: Vec<Event>,
        time: f64,
    ) -> Vec<String> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 1000.0))),
            events,
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(theme::CONTENT_BG))
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    manager.show(ui, rect, mods);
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

    fn pointer_button(position: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click_backup_at(
        ctx: &egui::Context,
        manager: &mut BackupManager,
        mods: &mut ModManager,
        target: Pos2,
        time: f64,
    ) -> f64 {
        run_backup_frame(ctx, manager, mods, vec![Event::PointerMoved(target)], time);
        run_backup_frame(
            ctx,
            manager,
            mods,
            vec![pointer_button(target, true)],
            time + 0.05,
        );
        run_backup_frame(
            ctx,
            manager,
            mods,
            vec![pointer_button(target, false)],
            time + 0.10,
        );
        run_backup_frame(ctx, manager, mods, Vec::new(), time + 0.25);
        time + 0.4
    }

    fn wait_for_job(
        ctx: &egui::Context,
        manager: &mut BackupManager,
        mods: &mut ModManager,
        mut time: f64,
    ) -> f64 {
        let deadline = Instant::now() + Duration::from_secs(10);
        while manager.job.is_some() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            run_backup_frame(ctx, manager, mods, Vec::new(), time);
            time += 0.05;
        }
        assert!(manager.job.is_none(), "backup job timed out");
        time
    }

    #[test]
    fn backup_page_lists_zip_files_and_shows_actions() {
        let temp = TempDir::new("ui");
        let root = temp.0.join("LMManager");
        fs::create_dir_all(root.join("Backups")).expect("create backups directory");
        fs::write(
            root.join("Backups").join("manual-backup.zip"),
            b"not read yet",
        )
        .expect("write backup file");
        fs::write(root.join("Backups").join("notes.txt"), b"ignore").expect("write non-zip");
        let mut mods = ModManager::from_root(root);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = BackupManager::default();
        let texts = run_backup_frame(&ctx, &mut manager, &mut mods, Vec::new(), 0.0);
        for expected in [
            "备份",
            "模组库压缩包",
            "导出模组库",
            "导入压缩包…",
            "备份文件夹",
            "manual-backup.zip",
            "导入",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        assert!(!texts.iter().any(|text| text == "notes.txt"));
        assert!(ctx.read_response(Id::unique(EXPORT_BUTTON_ID)).is_some());
        assert!(
            ctx.read_response(Id::unique(("backup_import_file", "manual-backup.zip")))
                .is_some()
        );
    }

    #[test]
    fn backup_page_selection_defaults_to_all_mods_and_can_toggle() {
        let temp = TempDir::new("ui-selection");
        let root = temp.0.join("source");
        write_demo_library(&root);
        add_second_demo_mod(&root);
        let mut mods = ModManager::from_root(root);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut manager = BackupManager::default();
        let texts = run_backup_frame(&ctx, &mut manager, &mut mods, Vec::new(), 0.0);
        for expected in [
            "选择要导出的模组",
            "已选择 2 / 2 个模组包",
            "全选",
            "取消全选",
            "导出模组库",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        assert_eq!(manager.selected_ids, HashSet::from([1, 2]));

        let first_rect = ctx
            .read_response(Id::unique(("backup_select", 1)))
            .expect("first selection row")
            .rect;
        let time = click_backup_at(&ctx, &mut manager, &mut mods, first_rect.center(), 1.0);
        let texts = run_backup_frame(&ctx, &mut manager, &mut mods, Vec::new(), time);
        assert_eq!(manager.selected_ids, HashSet::from([2]));
        for expected in ["已选择 1 / 2 个模组包", "导出已选（1）"] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }

        let clear_rect = ctx
            .read_response(Id::unique(CLEAR_SELECTION_BUTTON_ID))
            .expect("clear selection button")
            .rect;
        let time = click_backup_at(
            &ctx,
            &mut manager,
            &mut mods,
            clear_rect.center(),
            time + 0.5,
        );
        let texts = run_backup_frame(&ctx, &mut manager, &mut mods, Vec::new(), time);
        assert!(manager.selected_ids.is_empty());
        for expected in ["已选择 0 / 2 个模组包", "导出已选（0）"] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }

        let select_all_rect = ctx
            .read_response(Id::unique(SELECT_ALL_BUTTON_ID))
            .expect("select all button")
            .rect;
        let time = click_backup_at(
            &ctx,
            &mut manager,
            &mut mods,
            select_all_rect.center(),
            time + 0.5,
        );
        let texts = run_backup_frame(&ctx, &mut manager, &mut mods, Vec::new(), time);
        assert_eq!(manager.selected_ids, HashSet::from([1, 2]));
        assert!(texts.iter().any(|text| text == "导出模组库"));
        assert_eq!(mods.package_count().expect("package count"), 2);
    }

    #[test]
    fn backup_page_exports_and_imports_with_conflict_feedback() {
        let temp = TempDir::new("ui-flow");
        let source_root = temp.0.join("source");
        write_demo_library(&source_root);
        let mut source_mods = ModManager::from_root(source_root.clone());
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut source_manager = BackupManager::default();
        let texts = run_backup_frame(&ctx, &mut source_manager, &mut source_mods, Vec::new(), 0.0);
        assert!(texts.iter().any(|text| text == "1 个模组包"));
        let export_rect = ctx
            .read_response(Id::unique(EXPORT_BUTTON_ID))
            .expect("export button")
            .rect;
        let time = click_backup_at(
            &ctx,
            &mut source_manager,
            &mut source_mods,
            export_rect.center(),
            1.0,
        );
        let time = wait_for_job(&ctx, &mut source_manager, &mut source_mods, time);
        let backups = list_backup_files(&source_root.join(BACKUP_DIR_NAME)).expect("list backups");
        assert_eq!(backups.len(), 1);
        assert!(backups[0].file_name.ends_with(".zip"));
        let backup_path = backups[0].path.clone();

        let destination_root = temp.0.join("destination");
        fs::create_dir_all(destination_root.join(BACKUP_DIR_NAME))
            .expect("create backup directory");
        let backup_name = backups[0].file_name.clone();
        fs::copy(
            &backup_path,
            destination_root.join(BACKUP_DIR_NAME).join(&backup_name),
        )
        .expect("copy backup");
        let mut destination_mods = ModManager::from_root(destination_root);
        let mut destination_manager = BackupManager::default();
        let mut destination_time = time + 1.0;
        run_backup_frame(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            Vec::new(),
            destination_time,
        );
        // 滚动区域沿用上一帧的内容高度；先让新页面完成一次布局，再取得稳定的按钮位置。
        destination_time += 0.5;
        run_backup_frame(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            Vec::new(),
            destination_time,
        );
        let import_rect = ctx
            .read_response(Id::unique(("backup_import_file", backup_name.as_str())))
            .expect("backup import button")
            .rect;
        destination_time = click_backup_at(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            import_rect.center(),
            destination_time + 1.0,
        );
        destination_time = wait_for_job(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            destination_time,
        );
        let texts = run_backup_frame(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            Vec::new(),
            destination_time,
        );
        assert!(
            texts.iter().any(|text| text.contains("已导入 1 个模组包")),
            "unexpected import feedback: {texts:#?}"
        );
        assert_eq!(destination_mods.package_count().expect("package count"), 1);
        assert!(
            ctx.read_response(Id::unique(("backup_import_file", backup_name.as_str())))
                .is_some()
        );

        let import_rect = ctx
            .read_response(Id::unique(("backup_import_file", backup_name.as_str())))
            .expect("backup import button after restore")
            .rect;
        destination_time = click_backup_at(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            import_rect.center(),
            destination_time + 0.5,
        );
        destination_time = wait_for_job(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            destination_time,
        );
        let texts = run_backup_frame(
            &ctx,
            &mut destination_manager,
            &mut destination_mods,
            Vec::new(),
            destination_time,
        );
        for expected in [
            "已检查 1 个备份包，没有导入新模组：其中 1 个与现有模组冲突。",
            "以下模组与现有模组冲突，已跳过",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "missing {expected:?} in {texts:#?}"
            );
        }
        assert!(
            texts
                .iter()
                .any(|text| text.contains("Demo Mod：UniqueID 已存在"))
        );
        assert_eq!(destination_mods.package_count().expect("package count"), 1);
    }
}
