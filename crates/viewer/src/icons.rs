//! Shared vector icons drawn with egui::Painter, independent of font glyphs and PRO features.
//! 全模式共用的矢量图标模块（不依赖 PRO feature 与字体回退，彻底避免缺失方块）。
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use crate::i18n::t;

pub(crate) const CONTROL: f32 = 24.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Up,
    Down,
    More,
    Fold,
    Expand,
    Float,
    Dock,
    Close,
    Play,
    RotateLeft,
    RotateRight,
    Reset,
    Plus,
    Minus,
    RailCollapse,
    RailExpand,
    Power,
    Tool,
    Coordinates,
    Photometry,
    Growth,
    Preview,
    Files,
    Secondary,
    Histogram,
    Settings,
    Header,
}

/// Draw a vector icon centered in `center` inside an approximate 12×12 logical box.
pub(crate) fn paint_icon(painter: &egui::Painter, center: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    let thin = Stroke::new(1.25_f32, color);
    let seg = |a: Vec2, b: Vec2| painter.line_segment([center + a, center + b], stroke);
    match icon {
        Icon::Up | Icon::Down => {
            let d = if matches!(icon, Icon::Up) { -1. } else { 1. };
            seg(egui::vec2(0., -4.5 * d), egui::vec2(0., 4.5 * d));
            seg(egui::vec2(-3.5, 0.8 * d), egui::vec2(0., 4.5 * d));
            seg(egui::vec2(0., 4.5 * d), egui::vec2(3.5, 0.8 * d));
        }
        Icon::Fold => {
            seg(egui::vec2(-3.8, -1.8), egui::vec2(0., 2.2));
            seg(egui::vec2(0., 2.2), egui::vec2(3.8, -1.8));
        }
        Icon::Expand => {
            seg(egui::vec2(-1.8, -3.8), egui::vec2(2.2, 0.));
            seg(egui::vec2(2.2, 0.), egui::vec2(-1.8, 3.8));
        }
        Icon::RailCollapse => {
            for x in [-2.8, 1.4] {
                seg(egui::vec2(x - 1.5, -3.5), egui::vec2(x + 2.0, 0.));
                seg(egui::vec2(x + 2.0, 0.), egui::vec2(x - 1.5, 3.5));
            }
        }
        Icon::RailExpand => {
            for x in [-1.4, 2.8] {
                seg(egui::vec2(x + 1.5, -3.5), egui::vec2(x - 2.0, 0.));
                seg(egui::vec2(x - 2.0, 0.), egui::vec2(x + 1.5, 3.5));
            }
        }
        Icon::More => {
            for x in [-4., 0., 4.] {
                painter.circle_filled(center + egui::vec2(x, 0.), 1.25, color);
            }
        }
        Icon::Close => {
            seg(egui::vec2(-3.5, -3.5), egui::vec2(3.5, 3.5));
            seg(egui::vec2(-3.5, 3.5), egui::vec2(3.5, -3.5));
        }
        Icon::Float | Icon::Dock => {
            let rect = Rect::from_center_size(center, egui::vec2(11., 10.));
            painter.rect_stroke(rect, 1., stroke, egui::StrokeKind::Inside);
            seg(egui::vec2(-5.5, -2.), egui::vec2(5.5, -2.));
            if matches!(icon, Icon::Dock) {
                seg(egui::vec2(1., -2.), egui::vec2(1., 5.));
            } else {
                seg(egui::vec2(1., 1.), egui::vec2(5.5, -3.5));
            }
        }
        Icon::Play => {
            let points = vec![
                center + egui::vec2(-3.0, -4.0),
                center + egui::vec2(4.2, 0.0),
                center + egui::vec2(-3.0, 4.0),
            ];
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Icon::Plus => {
            seg(egui::vec2(-4., 0.), egui::vec2(4., 0.));
            seg(egui::vec2(0., -4.), egui::vec2(0., 4.));
        }
        Icon::Minus => {
            seg(egui::vec2(-4., 0.), egui::vec2(4., 0.));
        }
        Icon::RotateLeft | Icon::RotateRight => {
            let dir = if matches!(icon, Icon::RotateLeft) { -1. } else { 1. };
            let r = 4.6_f32;
            let mut pts = Vec::with_capacity(11);
            // Draw ~240° arc leaving top-side arrowhead opening.
            for step in 0..=10 {
                let frac = step as f32 / 10.;
                let angle = if dir < 0. {
                    -std::f32::consts::FRAC_PI_2 - 0.35 + frac * (std::f32::consts::PI * 1.45)
                } else {
                    -std::f32::consts::FRAC_PI_2 + 0.35 - frac * (std::f32::consts::PI * 1.45)
                };
                pts.push(center + egui::vec2(r * angle.cos(), r * angle.sin()));
            }
            painter.add(egui::Shape::line(pts.clone(), thin));
            if let Some(&tip) = pts.first() {
                painter.line_segment([tip, tip + egui::vec2(-dir * 3.2, -0.5)], thin);
                painter.line_segment([tip, tip + egui::vec2(dir * 0.4, -3.3)], thin);
            }
        }
        Icon::Reset => {
            let r = 4.2_f32;
            let mut pts = Vec::with_capacity(10);
            for step in 0..=9 {
                let a = -0.7 + (step as f32 / 9.) * 4.7;
                pts.push(center + egui::vec2(r * a.cos(), r * a.sin()));
            }
            painter.add(egui::Shape::line(pts.clone(), thin));
            if let Some(&tip) = pts.first() {
                painter.line_segment([tip, tip + egui::vec2(-3., -0.2)], thin);
                painter.line_segment([tip, tip + egui::vec2(-0.2, -3.)], thin);
            }
        }
        Icon::Power => {
            let r = 4.5_f32;
            let mut pts = Vec::with_capacity(11);
            for step in 0..=10 {
                let a = -std::f32::consts::FRAC_PI_2 + 0.55 + (step as f32 / 10.) * (std::f32::consts::TAU - 1.1);
                pts.push(center + egui::vec2(r * a.cos(), r * a.sin()));
            }
            painter.add(egui::Shape::line(pts, stroke));
            seg(egui::vec2(0., -5.5), egui::vec2(0., -0.5));
        }
        Icon::Tool => {
            // Sliders / tuning tool glyph
            for (y, dot_x) in [(-3.5, -1.5), (0., 2.0), (3.5, -2.0)] {
                painter.line_segment([center + egui::vec2(-5., y), center + egui::vec2(5., y)], thin);
                painter.circle_filled(center + egui::vec2(dot_x, y), 1.6, color);
            }
        }
        Icon::Coordinates => {
            painter.circle_stroke(center, 4.2, thin);
            seg(egui::vec2(-6., 0.), egui::vec2(-2.2, 0.));
            seg(egui::vec2(2.2, 0.), egui::vec2(6., 0.));
            seg(egui::vec2(0., -6.), egui::vec2(0., -2.2));
            seg(egui::vec2(0., 2.2), egui::vec2(0., 6.));
        }
        Icon::Photometry => {
            painter.circle_stroke(center, 2.4, stroke);
            painter.circle_stroke(center, 5.2, thin);
        }
        Icon::Growth => {
            seg(egui::vec2(-5., 4.5), egui::vec2(5., 4.5));
            seg(egui::vec2(-5., 4.5), egui::vec2(-5., -4.5));
            let curve = vec![
                center + egui::vec2(-4.5, 4.0),
                center + egui::vec2(-1.5, 0.5),
                center + egui::vec2(1.5, -2.5),
                center + egui::vec2(4.5, -3.5),
            ];
            painter.add(egui::Shape::line(curve, stroke));
        }
        Icon::Preview => {
            let rect = Rect::from_center_size(center, egui::vec2(11., 9.));
            painter.rect_stroke(rect, 1., thin, egui::StrokeKind::Inside);
            painter.circle_filled(center + egui::vec2(-2.5, -1.5), 1.2, color);
            let mtn = vec![
                center + egui::vec2(-4.5, 3.5),
                center + egui::vec2(-1.0, 0.0),
                center + egui::vec2(1.0, 1.8),
                center + egui::vec2(3.0, -0.8),
                center + egui::vec2(4.5, 3.5),
            ];
            painter.add(egui::Shape::line(mtn, thin));
        }
        Icon::Files => {
            let back = Rect::from_center_size(center + egui::vec2(1.5, -1.5), egui::vec2(8., 9.));
            let front = Rect::from_center_size(center + egui::vec2(-1.5, 1.5), egui::vec2(8., 9.));
            painter.rect_stroke(back, 1., thin, egui::StrokeKind::Inside);
            painter.rect_stroke(front, 1., stroke, egui::StrokeKind::Inside);
        }
        Icon::Secondary => {
            let left = Rect::from_center_size(center + egui::vec2(-3., 0.), egui::vec2(5., 9.));
            let right = Rect::from_center_size(center + egui::vec2(3., 0.), egui::vec2(5., 9.));
            painter.rect_stroke(left, 1., thin, egui::StrokeKind::Inside);
            painter.rect_stroke(right, 1., thin, egui::StrokeKind::Inside);
        }
        Icon::Histogram => {
            for (x, h) in [(-4.2, 3.0), (-1.4, 7.5), (1.4, 5.5), (4.2, 2.5)] {
                let r = Rect::from_min_max(
                    center + egui::vec2(x - 1.0, 4.5 - h),
                    center + egui::vec2(x + 1.0, 4.5),
                );
                painter.rect_filled(r, 0.5, color);
            }
        }
        Icon::Settings => {
            painter.circle_stroke(center, 2.8, stroke);
            for i in 0..6 {
                let a = i as f32 * std::f32::consts::FRAC_PI_3;
                let dir = egui::vec2(a.cos(), a.sin());
                painter.line_segment([center + dir * 3.3, center + dir * 5.2], stroke);
            }
        }
        Icon::Header => {
            for y in [-3.2, 0., 3.2] {
                painter.line_segment([center + egui::vec2(-4.5, y), center + egui::vec2(4.5, y)], stroke);
            }
        }
    }
}

/// Square icon button with uniform hit box and geometric center, independent of font baseline.
pub(crate) fn icon_button(ui: &mut egui::Ui, icon: Icon, label: &str) -> egui::Response {
    icon_button_sized(ui, icon, label, CONTROL.max(ui.spacing().interact_size.y))
}

pub(crate) fn icon_button_sized(ui: &mut egui::Ui, icon: Icon, label: &str, size: f32) -> egui::Response {
    let response = ui.allocate_response(Vec2::splat(size), Sense::click());
    let visuals = ui.style().interact(&response);
    ui.painter().rect_filled(response.rect, 3., visuals.weak_bg_fill);
    ui.painter().rect_stroke(response.rect, 3., visuals.bg_stroke, egui::StrokeKind::Inside);
    paint_icon(ui.painter(), response.rect.center(), icon, visuals.fg_stroke.color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
    response.on_hover_text(label)
}

/// Ghost (frameless until hovered) square icon button for dense bars and dismiss actions.
pub(crate) fn ghost_icon_button(ui: &mut egui::Ui, icon: Icon, label: &str, size: f32, tint: Option<Color32>) -> egui::Response {
    let response = ui.allocate_response(Vec2::splat(size), Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.is_pointer_button_down_on() {
        ui.painter().rect_filled(response.rect, 3., visuals.weak_bg_fill);
        ui.painter().rect_stroke(response.rect, 3., visuals.bg_stroke, egui::StrokeKind::Inside);
    }
    paint_icon(ui.painter(), response.rect.center(), icon, tint.unwrap_or(visuals.fg_stroke.color));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
    response.on_hover_text(label)
}

/// Shared overflow/info menu button identical in Mini and PRO builds.
pub(crate) fn information(ui: &mut egui::Ui, id: impl std::hash::Hash, body: impl FnOnce(&mut egui::Ui)) {
    ui.push_id(id, |ui| {
        let response = icon_button(ui, Icon::More, t("Info"));
        egui::Popup::menu(&response)
            .style(crate::ui_style::menu_style)
            .show(|ui| {
                ui.set_max_width(360.);
                body(ui);
            });
    });
}
