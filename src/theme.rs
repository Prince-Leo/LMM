use std::{
    fs,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

#[cfg(target_os = "windows")]
use std::env;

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
static SYSTEM_FONTS: OnceLock<(Option<FontData>, Option<FontData>)> = OnceLock::new();
#[cfg(target_os = "windows")]
static AUXILIARY_FONTS: OnceLock<AuxiliaryFonts> = OnceLock::new();

#[cfg(target_os = "windows")]
struct AuxiliaryFonts {
    latin: Option<FontData>,
    symbol: Option<FontData>,
    mono: Option<FontData>,
}

/// 使用系统自带的中文字体，并固定使用浅色主题。
pub fn configure(ctx: &egui::Context) {
    // Windows 下不再内嵌 Ubuntu-Light / Hack（合计约 655 KB）：正文本来就把系统字体排在首位，
    // 只在字体缺少个别字形时回退到系统拉丁/符号字体；非 Windows 保留原默认字体内嵌回退。
    #[cfg(target_os = "windows")]
    let mut fonts: FontDefinitions = FontDefinitions::empty();
    #[cfg(not(target_os = "windows"))]
    let mut fonts = FontDefinitions::default();

    let (regular_font, bold_font) = system_fonts();
    let has_regular = regular_font.is_some();
    if let Some(regular_font) = regular_font.clone() {
        fonts
            .font_data
            .insert("system-cjk".to_owned(), Arc::new(regular_font));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "system-cjk".to_owned());
    }

    #[cfg(target_os = "windows")]
    {
        let auxiliary = auxiliary_fonts();
        let mut proportional = fonts
            .families
            .remove(&FontFamily::Proportional)
            .unwrap_or_default();
        let mut mono_family = Vec::new();
        for (key, font, primary_mono) in [
            ("system-latin", &auxiliary.latin, false),
            ("system-symbol", &auxiliary.symbol, false),
            ("system-mono", &auxiliary.mono, true),
        ] {
            if let Some(font) = font {
                fonts
                    .font_data
                    .insert(key.to_owned(), Arc::new(font.clone()));
                if !primary_mono {
                    proportional.push(key.to_owned());
                }
                if primary_mono {
                    mono_family.push(key.to_owned());
                }
            }
        }
        if has_regular {
            mono_family.push("system-cjk".to_owned());
        }
        for name in &proportional {
            if !mono_family.contains(name) {
                mono_family.push(name.clone());
            }
        }
        fonts
            .families
            .insert(FontFamily::Proportional, proportional);
        fonts.families.insert(FontFamily::Monospace, mono_family);
    }

    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut bold_family = Vec::new();
    if let Some(bold_font) = bold_font.clone() {
        fonts
            .font_data
            .insert("system-cjk-bold".to_owned(), Arc::new(bold_font));
        bold_family.push("system-cjk-bold".to_owned());
    }
    if has_regular {
        bold_family.push("system-cjk".to_owned());
    }
    for name in fallback {
        if !bold_family.contains(&name) {
            bold_family.push(name);
        }
    }
    fonts
        .families
        .insert(FontFamily::Name(BOLD_FAMILY.into()), bold_family);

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

fn system_fonts() -> &'static (Option<FontData>, Option<FontData>) {
    SYSTEM_FONTS.get_or_init(|| {
        #[cfg(target_os = "windows")]
        let (regular, bold) = {
            let root = env::var_os("WINDIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            let fonts = root.join("Fonts");
            let regular = ["msyh.ttc", "msyh.ttf", "simhei.ttf", "simsun.ttc"]
                .iter()
                .map(|name| fonts.join(name))
                .collect::<Vec<_>>();
            let bold = [
                "msyhbd.ttc",
                "msyhbd.ttf",
                "simhei.ttf",
                "msyh.ttc",
                "simsun.ttc",
            ]
            .iter()
            .map(|name| fonts.join(name))
            .collect::<Vec<_>>();
            (regular, bold)
        };
        #[cfg(target_os = "macos")]
        let (regular, bold) = {
            let regular = [
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/STHeiti Light.ttc",
                "/Library/Fonts/Arial Unicode.ttf",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
            let bold = [
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/STHeiti Medium.ttc",
                "/System/Library/Fonts/STHeiti Light.ttc",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
            (regular, bold)
        };
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let (regular, bold) = {
            let regular = [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
            let bold = [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
                "/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            ]
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
            (regular, bold)
        };
        (load_font(&regular), load_font(&bold))
    })
}

#[cfg(target_os = "windows")]
fn auxiliary_fonts() -> &'static AuxiliaryFonts {
    AUXILIARY_FONTS.get_or_init(|| {
        let root = env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let fonts = root.join("Fonts");
        let load = |names: &[&str]| {
            load_font(
                &names
                    .iter()
                    .map(|name| fonts.join(name))
                    .collect::<Vec<_>>(),
            )
        };
        AuxiliaryFonts {
            latin: load(&["segoeui.ttf", "arial.ttf"]),
            symbol: load(&["seguisym.ttf", "segoeui.ttf", "arial.ttf"]),
            mono: load(&[
                "consola.ttf",
                "CascadiaMono.ttf",
                "lucon.ttf",
                "segoeui.ttf",
            ]),
        }
    })
}

fn load_font(candidates: &[PathBuf]) -> Option<FontData> {
    candidates
        .iter()
        .find_map(|path| fs::read(path).ok().map(FontData::from_owned))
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
