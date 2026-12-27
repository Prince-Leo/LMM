use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Frame, Key, Pos2, Rect, Sense, Shadow, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::icons::{self, NavIcon};
use crate::theme;

/// 左侧导航的全部页面。其他页面当前有意保持空白。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Manage,
    Tour,
    Download,
    Backup,
    About,
    Settings,
}

impl Page {
    pub const ALL: [Self; 7] = [
        Self::Home,
        Self::Manage,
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
            Self::Tour => 2,
            Self::Download => 3,
            Self::Backup => 4,
            Self::About => 5,
            Self::Settings => 6,
        }
    }
}

pub struct LmmApp {
    current: Page,
}

impl Default for LmmApp {
    fn default() -> Self {
        Self {
            current: Page::Home,
        }
    }
}

impl LmmApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::configure(&cc.egui_ctx);
        Self::default()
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
        self.footer(&painter, rect);
    }

    fn brand(&self, painter: &egui::Painter, rect: Rect) {
        let logo = Rect::from_min_size(
            pos2(rect.left() + 24.0, rect.top() + 28.0),
            vec2(44.0, 44.0),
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
            pos2(logo.right() + 14.0, rect.top() + 39.0),
            Align2::LEFT_CENTER,
            "LMM",
            theme::bold(25.0),
            Color32::from_rgb(246, 248, 253),
        );
        painter.text(
            pos2(logo.right() + 15.0, rect.top() + 64.0),
            Align2::LEFT_CENTER,
            "星露谷mod管理器",
            theme::regular(11.5),
            theme::SIDEBAR_MUTED,
        );
    }

    fn navigation(&mut self, ui: &mut Ui, painter: &egui::Painter, rect: Rect) {
        painter.text(
            pos2(rect.left() + 30.0, rect.top() + 123.0),
            Align2::LEFT_CENTER,
            "导航",
            theme::regular(11.5),
            Color32::from_rgb(111, 124, 153),
        );

        let item_size = vec2(rect.width() - 32.0, 46.0);
        let mut y = rect.top() + 143.0;

        for page in Page::ALL {
            let item_rect = Rect::from_min_size(pos2(rect.left() + 16.0, y), item_size);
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

            y += item_size.y + 6.0;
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

    fn home(&self, ui: &mut Ui, rect: Rect) {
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

        let emblem_center = center + vec2(0.0, -50.0);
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

        paint_welcome_title(&painter, center + vec2(0.0, 28.0));
        painter.text(
            center + vec2(0.0, 91.0),
            Align2::CENTER_CENTER,
            "祝您游玩愉快！",
            theme::regular(22.0),
            theme::TEXT_SECONDARY,
        );
    }
}

impl LmmApp {
    /// 供 eframe 和无窗口的 egui 测试共同使用的界面入口。
    fn show_ui(&mut self, ui: &mut Ui) {
        if ui.input(|input| input.key_pressed(Key::ArrowDown)) {
            self.step_page(1);
        }
        if ui.input(|input| input.key_pressed(Key::ArrowUp)) {
            self.step_page(-1);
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
                if self.current == Page::Home {
                    self.home(ui, ui.max_rect());
                }
                // 其余页面目前保持空白，仅保留背景。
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
    let height = 360.0_f32.min(content.height() - 48.0);
    Rect::from_center_size(content.center(), vec2(width, height))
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

    fn run_frame(
        ctx: &egui::Context,
        app: &mut LmmApp,
        events: Vec<Event>,
        time: f64,
    ) -> Vec<String> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 720.0))),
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

    #[test]
    fn navigation_matches_the_requested_order() {
        let labels: Vec<&str> = Page::ALL.iter().map(|page| page.label()).collect();
        assert_eq!(
            labels,
            ["首页", "管理", "游览", "下载", "备份", "关于", "设置"]
        );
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
        let content = Rect::from_min_size(pos2(232.0, 0.0), vec2(888.0, 720.0));
        let card = home_card_rect(content);
        assert_eq!(card.center(), content.center());
        assert!(card.left() > content.left());
        assert!(card.right() < content.right());
        assert!(card.top() > content.top());
        assert!(card.bottom() < content.bottom());
    }

    #[test]
    fn pointer_clicks_switch_pages_and_only_home_has_content() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = LmmApp::default();

        let home_texts = run_frame(&ctx, &mut app, Vec::new(), 0.0);
        assert!(home_texts.iter().any(|text| text == "星露谷mod管理器"));
        assert!(home_texts.iter().any(|text| text == "欢迎使用"));
        assert!(home_texts.iter().any(|text| text == "祝您游玩愉快！"));

        // “管理”位于第二项，中心点为 (116, 218)。
        click_at(&ctx, &mut app, pos2(116.0, 218.0), 1.0);
        assert_eq!(app.current_page(), Page::Manage);
        let blank_texts = run_frame(&ctx, &mut app, Vec::new(), 2.0);
        assert!(blank_texts.iter().any(|text| text == "导航"));
        assert!(blank_texts.iter().any(|text| text == "管理"));
        assert!(!blank_texts.iter().any(|text| text == "欢迎使用"));
        assert!(!blank_texts.iter().any(|text| text == "祝您游玩愉快！"));

        // 第 5 项是“备份”，第 6 项是“关于”。
        click_at(&ctx, &mut app, pos2(116.0, 374.0), 2.5);
        assert_eq!(app.current_page(), Page::Backup);
        click_at(&ctx, &mut app, pos2(116.0, 426.0), 3.0);
        assert_eq!(app.current_page(), Page::About);

        // 点击“首页”后欢迎内容恢复。
        click_at(&ctx, &mut app, pos2(116.0, 166.0), 4.0);
        assert_eq!(app.current_page(), Page::Home);
        let home_again = run_frame(&ctx, &mut app, Vec::new(), 5.0);
        assert!(home_again.iter().any(|text| text == "欢迎使用"));
        assert!(home_again.iter().any(|text| text == "祝您游玩愉快！"));
    }
}
