use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use eframe::egui::{
    Color32, CornerRadius, IconData, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2,
    vec2,
};

/// 左侧导航使用的线性图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    Home,
    Manage,
    Localize,
    Tour,
    Download,
    About,
    Backup,
    Settings,
}

/// 用圆角矩形边界三角形扇面绘制左右渐变的圆角色块。
pub fn gradient_round_rect(painter: &Painter, rect: Rect, radius: f32, from: Color32, to: Color32) {
    let width = rect.width().max(1.0);
    let radius = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    let color_at = |x: f32| {
        let t = ((x - rect.left()) / width).clamp(0.0, 1.0);
        Color32::from_rgb(
            lerp_u8(from.r(), to.r(), t),
            lerp_u8(from.g(), to.g(), t),
            lerp_u8(from.b(), to.b(), t),
        )
    };

    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), color_at(rect.center().x));

    let corners = [
        (
            pos2(rect.left() + radius, rect.top() + radius),
            PI,
            PI + FRAC_PI_2,
        ),
        (
            pos2(rect.right() - radius, rect.top() + radius),
            PI + FRAC_PI_2,
            TAU,
        ),
        (
            pos2(rect.right() - radius, rect.bottom() - radius),
            0.0,
            FRAC_PI_2,
        ),
        (
            pos2(rect.left() + radius, rect.bottom() - radius),
            FRAC_PI_2,
            PI,
        ),
    ];
    const SEGMENTS: usize = 10;
    for (corner_center, start, end) in corners {
        for step in 0..=SEGMENTS {
            let angle = start + (end - start) * (step as f32 / SEGMENTS as f32);
            let position = corner_center + vec2(angle.cos(), angle.sin()) * radius;
            mesh.colored_vertex(position, color_at(position.x));
        }
    }

    let boundary_vertices = mesh.vertices.len() as u32 - 1;
    for index in 0..boundary_vertices {
        mesh.add_triangle(0, index + 1, (index + 1) % boundary_vertices + 1);
    }
    painter.add(Shape::mesh(mesh));
}

/// 品牌图形中的四角星。
pub fn paint_sparkle(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let inner_radius = radius * 0.31;
    let mut points = Vec::with_capacity(8);
    for index in 0..8 {
        let angle = -FRAC_PI_2 + index as f32 * FRAC_PI_4;
        let radius = if index % 2 == 0 { radius } else { inner_radius };
        points.push(center + vec2(angle.cos(), angle.sin()) * radius);
    }
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// 绘制导航图标。所有坐标都相对于图标中心点。
pub fn paint_nav_icon(
    painter: &Painter,
    icon: NavIcon,
    center: Pos2,
    color: Color32,
    selected: bool,
) {
    let stroke = Stroke::new(if selected { 2.0 } else { 1.8 }, color);
    let p = |x: f32, y: f32| center + vec2(x, y);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            stroke,
        ));
    };

    match icon {
        NavIcon::Home => {
            line(&[(-9.5, -0.5), (0.0, -9.5), (9.5, -0.5)]);
            line(&[(-7.0, -1.8), (-7.0, 8.5), (7.0, 8.5), (7.0, -1.8)]);
            line(&[(-2.5, 8.5), (-2.5, 3.2), (2.5, 3.2), (2.5, 8.5)]);
        }
        NavIcon::Manage => {
            for (x, y) in [(-6.1, -6.1), (1.3, -6.1), (-6.1, 1.3), (1.3, 1.3)] {
                painter.rect_stroke(
                    Rect::from_min_size(p(x, y), vec2(4.8, 4.8)),
                    CornerRadius::same(1),
                    stroke,
                    StrokeKind::Middle,
                );
            }
        }
        NavIcon::Localize => {
            painter.circle_stroke(center, 9.0, stroke);
            line(&[(-8.8, 0.0), (8.8, 0.0)]);
            line(&[
                (0.0, -8.8),
                (-4.0, -4.6),
                (-4.4, 0.0),
                (-4.0, 4.6),
                (0.0, 8.8),
            ]);
            line(&[(0.0, -8.8), (4.0, -4.6), (4.4, 0.0), (4.0, 4.6), (0.0, 8.8)]);
        }
        NavIcon::Tour => {
            painter.circle_stroke(center, 9.2, stroke);
            let needle = [p(4.6, -7.3), p(1.7, 1.7), p(-4.6, 7.3), p(-1.7, -1.7)];
            painter.add(Shape::closed_line(needle.to_vec(), stroke));
            painter.circle_filled(center, 1.45, color);
        }
        NavIcon::Download => {
            line(&[(0.0, -9.2), (0.0, 2.6)]);
            line(&[(-4.5, -1.7), (0.0, 2.8), (4.5, -1.7)]);
            line(&[(-9.0, 4.4), (-9.0, 8.6), (9.0, 8.6), (9.0, 4.4)]);
        }
        NavIcon::About => {
            painter.circle_stroke(center, 9.2, stroke);
            painter.circle_filled(p(0.0, -4.6), 1.45, color);
            line(&[(0.0, -1.4), (0.0, 5.7)]);
        }
        NavIcon::Backup => {
            painter.rect_stroke(
                Rect::from_center_size(p(0.0, -6.4), vec2(18.0, 4.6)),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Middle,
            );
            line(&[(-7.6, -4.1), (-7.6, 8.6), (7.6, 8.6), (7.6, -4.1)]);
            line(&[(0.0, 4.8), (0.0, -0.7)]);
            line(&[(-3.3, 2.2), (0.0, -1.2), (3.3, 2.2)]);
        }
        NavIcon::Settings => {
            painter.circle_stroke(center, 3.0, stroke);
            painter.circle_stroke(center, 6.5, stroke);
            for index in 0..8 {
                let angle = index as f32 * TAU / 8.0 + PI / 8.0;
                let direction = vec2(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + direction * 7.2, center + direction * 9.8],
                    Stroke::new(stroke.width + 0.3, color),
                );
            }
        }
    }
}

/// 设置页“游戏路径”卡片使用的文件夹线性图标。
pub fn paint_folder_icon(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    let point = |x: f32, y: f32| center + vec2(x, y);
    painter.add(Shape::line(
        vec![
            point(-10.0, -6.5),
            point(-4.0, -6.5),
            point(-1.8, -3.8),
            point(10.0, -3.8),
        ],
        stroke,
    ));
    painter.add(Shape::line(
        vec![
            point(-10.0, -6.5),
            point(-10.0, 8.2),
            point(10.0, 8.2),
            point(10.0, -3.8),
        ],
        stroke,
    ));
}

/// 运行时绘制 64×64 应用图标，不依赖图片或额外解码库。
pub fn app_icon() -> IconData {
    const SIZE: u32 = 64;
    IconData {
        rgba: render_app_icon_rgba(SIZE),
        width: SIZE,
        height: SIZE,
    }
}

fn render_app_icon_rgba(size: u32) -> Vec<u8> {
    const SAMPLES: usize = 4;
    let size = size as usize;
    let scale = size as f32 / 64.0;
    let bounds = 3.0 * scale;
    let corner_radius = 15.0 * scale;
    let mut rgba = Vec::with_capacity(size * size * 4);
    let half_inner = size as f32 / 2.0 - bounds - corner_radius;

    for y in 0..size {
        for x in 0..size {
            let mut covered = 0u32;
            let mut red = 0.0;
            let mut green = 0.0;
            let mut blue = 0.0;

            for sample_y in 0..SAMPLES {
                for sample_x in 0..SAMPLES {
                    let px = x as f32 + (sample_x as f32 + 0.5) / SAMPLES as f32;
                    let py = y as f32 + (sample_y as f32 + 0.5) / SAMPLES as f32;

                    let dx = ((px - size as f32 / 2.0).abs() - half_inner).max(0.0);
                    let dy = ((py - size as f32 / 2.0).abs() - half_inner).max(0.0);
                    if dx * dx + dy * dy > corner_radius * corner_radius {
                        continue;
                    }

                    let t = ((px - bounds) + (py - bounds)) / (2.0 * (size as f32 - 2.0 * bounds));
                    let mut color = [
                        lerp_f32(126.0, 78.0, t),
                        lerp_f32(114.0, 65.0, t),
                        lerp_f32(250.0, 220.0, t),
                    ];

                    let star =
                        (px - 30.0 * scale).abs().powf(0.62) + (py - 32.0 * scale).abs().powf(0.62);
                    if star <= (17.0 * scale).powf(0.62) {
                        color = [255.0, 255.0, 255.0];
                    }

                    let dot_x = px - 46.5 * scale;
                    let dot_y = py - 20.5 * scale;
                    if dot_x * dot_x + dot_y * dot_y <= (3.1 * scale) * (3.1 * scale) {
                        color = [174.0, 240.0, 225.0];
                    }

                    covered += 1;
                    red += color[0];
                    green += color[1];
                    blue += color[2];
                }
            }

            let total_samples = (SAMPLES * SAMPLES) as f32;
            let coverage = covered as f32 / total_samples;
            if covered == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                rgba.extend_from_slice(&[
                    (red / covered as f32).round() as u8,
                    (green / covered as f32).round() as u8,
                    (blue / covered as f32).round() as u8,
                    (coverage * 255.0).round() as u8,
                ]);
            }
        }
    }

    rgba
}

fn lerp_u8(from: u8, to: u8, t: f32) -> u8 {
    (f32::from(from) + (f32::from(to) - f32::from(from)) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn lerp_f32(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t.clamp(0.0, 1.0)
}
