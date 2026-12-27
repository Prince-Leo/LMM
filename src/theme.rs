use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, TextStyle, ThemePreference,
};

pub const SIDEBAR_WIDTH: f32 = 201.0;

pub const SIDEBAR_BG: Color32 = Color32::from_rgb(20, 26, 43);
pub const SIDEBAR_BORDER: Color32 = Color32::from_rgb(39, 48, 72);
pub const SIDEBAR_TEXT: Color32 = Color32::from_rgb(166, 176, 198);
pub const SIDEBAR_ICON: Color32 = Color32::from_rgb(130, 143, 169);
pub const SIDEBAR_MUTED: Color32 = Color32::from_rgb(108, 121, 149);

pub const CONTENT_BG: Color32 = Color32::from_rgb(246, 247, 251);
pub const CARD_BG: Color32 = Color32::from_rgb(255, 255, 255);
pub const CARD_BORDER: Color32 = Color32::from_rgb(233, 237, 245);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(27, 33, 52);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(100, 110, 133);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(134, 144, 164);

pub const ACCENT: Color32 = Color32::from_rgb(99, 84, 235);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(132, 117, 250);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(83, 69, 218);
pub const MINT: Color32 = Color32::from_rgb(174, 240, 225);

pub const FIELD_BG: Color32 = Color32::from_rgb(248, 249, 252);
pub const FIELD_BORDER: Color32 = Color32::from_rgb(220, 225, 236);
pub const DIVIDER: Color32 = Color32::from_rgb(237, 240, 246);
pub const SUCCESS: Color32 = Color32::from_rgb(28, 143, 108);
pub const WARNING: Color32 = Color32::from_rgb(178, 108, 20);
pub const DANGER: Color32 = Color32::from_rgb(190, 71, 77);

const BOLD_FAMILY: &str = "LMM Bold";

/// 加载内置中文字体，并固定使用浅色主题。
pub fn configure(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "noto-sans-sc".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/NotoSansSC-Regular.otf"
        ))),
    );
    fonts.font_data.insert(
        "noto-sans-sc-bold".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/NotoSansSC-Bold.otf"
        ))),
    );

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "noto-sans-sc".to_owned());
    fonts.families.insert(
        FontFamily::Name(BOLD_FAMILY.into()),
        vec!["noto-sans-sc-bold".to_owned(), "noto-sans-sc".to_owned()],
    );

    ctx.set_fonts(fonts);
    ctx.set_theme(ThemePreference::Light);
    ctx.all_styles_mut(|style| {
        style.text_styles.insert(TextStyle::Body, regular(14.0));
        style.text_styles.insert(TextStyle::Button, regular(14.0));
        style.text_styles.insert(TextStyle::Heading, bold(24.0));
        style.visuals.panel_fill = CONTENT_BG;
        style.visuals.override_text_color = Some(TEXT_PRIMARY);
    });
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

/// 在线性 RGB 通道中混合两个颜色，用于悬停、按压等状态过渡。
pub fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
        channel(from.a(), to.a()),
    )
}
