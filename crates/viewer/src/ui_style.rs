//! Shared compact controls and semantic design system for Mini/PRO, images/spectra and docked/floating tools.
//! Mini/PRO、图像/光谱及停靠/浮动工具共用语义设计系统与紧凑控件；不修改科学绘图或数据配色。
use eframe::egui::{self, Color32, CornerRadius, Sense, Stroke, Vec2};
use std::sync::Arc;
use crate::icons::{self, Icon};

const CORNER: CornerRadius = CornerRadius::same(3);
const CARD_CORNER: CornerRadius = CornerRadius::same(4);
const BUTTON_PADDING: egui::Vec2 = egui::vec2(7., 4.);
const ROW_GAP: f32 = 4.;
const TITLE_FONT_SIZE: f32 = 12.;

/// Semantic color tokens exposed to every viewer module across Dark / Light / Night themes.
/// 面向全局 UI 的语义色板；Night 主题严格全红以保护暗适应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ThemeColors {
    pub surface_canvas: Color32,
    pub surface_panel: Color32,
    pub surface_raised: Color32,
    pub border_subtle: Color32,
    pub accent_fill: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub danger_fill: Color32,
    pub success: Color32,
    pub info: Color32,
    pub brand: Color32,
    pub histogram_bar: Color32,
    pub histogram_marker: Color32,
    pub overlay_accent: Color32,
    pub empty_text: Color32,
    pub warning: Color32,
    pub error: Color32,
}

impl ThemeColors {
    pub(crate) fn for_theme(name: &str) -> Self {
        let rgb = Color32::from_rgb;
        match name {
            "Light" => Self {
                surface_canvas: rgb(230, 235, 241),
                surface_panel: rgb(242, 245, 248),
                surface_raised: rgb(252, 253, 255),
                border_subtle: rgb(196, 206, 217),
                accent_fill: rgb(14, 118, 145),
                accent_hover: rgb(11, 98, 122),
                on_accent: rgb(252, 254, 255),
                danger: rgb(180, 42, 41),
                danger_fill: rgb(252, 232, 232),
                success: rgb(24, 126, 72),
                info: rgb(26, 102, 168),
                brand: rgb(12, 98, 124),
                histogram_bar: rgb(42, 128, 158),
                histogram_marker: rgb(176, 98, 12),
                overlay_accent: rgb(180, 108, 0),
                empty_text: rgb(92, 106, 122),
                warning: rgb(160, 86, 15),
                error: rgb(180, 42, 41),
            },
            "Night" => Self {
                // Red-only UI across every shell surface, icon, marker and status indicator.
                // 夜间模式所有外壳、图标、标尺与状态色均严格全红。
                surface_canvas: rgb(8, 0, 0),
                surface_panel: rgb(18, 0, 0),
                surface_raised: rgb(27, 0, 0),
                border_subtle: rgb(66, 0, 0),
                accent_fill: rgb(135, 0, 0),
                accent_hover: rgb(168, 0, 0),
                on_accent: rgb(255, 0, 0),
                danger: rgb(255, 0, 0),
                danger_fill: rgb(62, 0, 0),
                success: rgb(195, 0, 0),
                info: rgb(180, 0, 0),
                brand: rgb(235, 0, 0),
                histogram_bar: rgb(140, 0, 0),
                histogram_marker: rgb(245, 0, 0),
                overlay_accent: rgb(235, 0, 0),
                empty_text: rgb(155, 0, 0),
                warning: rgb(235, 0, 0),
                error: rgb(255, 0, 0),
            },
            _ => Self {
                surface_canvas: rgb(13, 17, 23),
                surface_panel: rgb(22, 25, 30),
                surface_raised: rgb(33, 38, 45),
                border_subtle: rgb(50, 57, 66),
                accent_fill: rgb(30, 118, 142),
                accent_hover: rgb(40, 140, 166),
                on_accent: rgb(244, 250, 252),
                danger: rgb(240, 113, 113),
                danger_fill: rgb(68, 30, 34),
                success: rgb(88, 196, 134),
                info: rgb(104, 178, 224),
                brand: rgb(100, 210, 225),
                // Preserve exact dark-theme bar color relied on by histogram geometry tests.
                histogram_bar: rgb(75, 155, 185),
                histogram_marker: Color32::YELLOW,
                overlay_accent: Color32::YELLOW,
                empty_text: rgb(145, 157, 172),
                warning: rgb(236, 175, 84),
                error: rgb(240, 113, 113),
            },
        }
    }
}

pub(crate) fn colors(ctx: &egui::Context) -> ThemeColors {
    ctx.data(|data| data.get_temp::<ThemeColors>(egui::Id::new("fv-theme-colors")))
        .unwrap_or_else(|| ThemeColors::for_theme(if ctx.style().visuals.dark_mode { "Dark" } else { "Light" }))
}

/// Titles reuse the existing font family, without reducing body or plot text.
/// 标题复用既有字体族；不缩小正文或绘图字号。
pub(crate) fn title_font(style: &egui::Style) -> egui::FontId {
    let mut font = egui::TextStyle::Button.resolve(style);
    font.size = TITLE_FONT_SIZE;
    font
}

pub(crate) fn window_caption(ctx: &egui::Context, title: &str) -> Arc<egui::Galley> {
    let style = ctx.style();
    ctx.fonts(|fonts| fonts.layout_no_wrap(title.into(), title_font(&style), style.visuals.strong_text_color()))
}

/// egui adds the frame's vertical margin to its title row. Keep that margin in
/// the body instead, so the title itself has the same height as a toolbar row.
/// egui 会把 frame 上下边距叠加到标题行；将它们留在正文中，使标题与工具栏等高。
pub(crate) fn compact_window_frame(ctx: &egui::Context) -> egui::Frame {
    let mut frame = egui::Frame::window(&ctx.style());
    frame.inner_margin.top = 0;
    frame.inner_margin.bottom = 0;
    frame
}

pub(crate) fn window_body_margin(ctx: &egui::Context) -> egui::Margin {
    let margin = ctx.style().spacing.window_margin;
    egui::Margin { left: 0, right: 0, top: margin.top, bottom: margin.bottom }
}

/// Resize memory stores the original content size, not the restored body padding.
/// resize 仍保存原内容尺寸；补回正文边距时只扩展 egui 的内部尺寸。
pub(crate) fn padded_window_size(ctx: &egui::Context, size: egui::Vec2) -> egui::Vec2 {
    size + egui::vec2(0., window_body_margin(ctx).sum().y)
}

// A frame derives the child bounds before layout. Adjusting a Resize Ui's cursor
// after its minimum size is set would accumulate padding on every repaint.
// Frame 先计算正文边界；在 Resize 的最小尺寸确定后手动追加边距会逐帧累积。
pub(crate) fn window_body<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let margin = window_body_margin(ui.ctx());
    egui::Frame::NONE.inner_margin(margin).show(ui, body).inner
}

pub(crate) fn window_title_rect(ctx: &egui::Context, outer: egui::Rect) -> egui::Rect {
    let style = ctx.style();
    let mut rect = outer.shrink(style.visuals.window_stroke.width);
    rect.max.y = rect.min.y + style.spacing.interact_size.y;
    rect
}

fn title_weight_offset(ctx: &egui::Context) -> egui::Vec2 {
    egui::vec2(0.3 / ctx.pixels_per_point(), 0.)
}

pub(crate) fn paint_weighted_title(painter: &egui::Painter, position: egui::Pos2, galley: Arc<egui::Galley>, color: Color32) {
    let offset = title_weight_offset(painter.ctx());
    painter.galley(position - offset, galley.clone(), color);
    painter.galley(position + offset, galley, color);
}

/// Weight only the exact native title galley in this window's title rectangle.
/// Cloning its painted shape preserves native fade opacity, clipping and layer.
/// 只加重当前窗口标题矩形内的原始 galley；复制既有 shape 保留淡入淡出、裁剪与层级。
pub(crate) fn weight_window_title(ctx: &egui::Context, response: &egui::Response, caption: &Arc<egui::Galley>) {
    weight_window_title_reserved(ctx, response, caption, 0.);
}
pub(crate) fn weight_window_title_reserved(ctx: &egui::Context, response: &egui::Response, caption: &Arc<egui::Galley>, reserved: f32) {
    let row = window_title_rect(ctx, response.rect);
    let inset = row.height() + ctx.style().spacing.item_spacing.x;
    let mut clip = row.shrink2(egui::vec2(inset, 0.));
    clip.max.x = (clip.max.x - reserved).max(clip.min.x);
    let offset = title_weight_offset(ctx);
    ctx.graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(response.layer_id) else { return; };
        let source = {
            let mut matches = list.all_entries().enumerate().filter_map(|(index, shape)| {
                let egui::epaint::Shape::Text(text) = &shape.shape else { return None; };
                (Arc::ptr_eq(&text.galley, caption) && row.contains(text.pos + text.galley.rect.center().to_vec2()))
                    .then(|| (index, shape.clip_rect.intersect(clip), text.clone()))
            });
            let first = matches.next();
            if matches.next().is_some() { return; }
            first
        };
        if let Some((index, clip, mut text)) = source {
            if reserved > 0. { text.pos.x = clip.center().x - text.galley.size().x / 2.; }
            let mut left = text.clone();
            let mut right = text;
            left.pos -= offset;
            right.pos += offset;
            list.set(egui::layers::ShapeIdx(index), clip, egui::epaint::Shape::Text(left));
            list.add(clip, egui::epaint::Shape::Text(right));
        }
    });
}

/// Elevated card container with subtle border (avoids double-nested heavy group borders).
pub(crate) fn card_frame(ctx: &egui::Context) -> egui::Frame {
    let c = colors(ctx);
    egui::Frame::new()
        .fill(c.surface_raised)
        .stroke(Stroke::new(1., c.border_subtle))
        .corner_radius(CARD_CORNER)
        .inner_margin(6.)
}

/// Outer workspace surface without redundant outer border chrome.
pub(crate) fn workspace_frame(ctx: &egui::Context) -> egui::Frame {
    let c = colors(ctx);
    egui::Frame::new()
        .fill(c.surface_panel)
        .stroke(Stroke::new(1., c.border_subtle))
        .corner_radius(CARD_CORNER)
        .inner_margin(6.)
}

/// Subtle uppercase/muted section heading with consistent vertical rhythm.
pub(crate) fn section_header(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.);
    ui.label(egui::RichText::new(title).size(TITLE_FONT_SIZE).strong().color(ui.visuals().weak_text_color()));
}

/// Primary CTA button with accent fill and optional leading vector Play icon.
pub(crate) fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    primary_action_button(ui, true, None, label, None)
}

/// Primary CTA button with optional leading vector icon and disabled-reason tooltip.
pub(crate) fn primary_action_button(
    ui: &mut egui::Ui,
    enabled: bool,
    icon: Option<Icon>,
    label: &str,
    disabled_reason: Option<&str>,
) -> egui::Response {
    let c = colors(ui.ctx());
    let response = ui.add_enabled_ui(enabled, |ui| {
        let style = ui.style_mut();
        style.visuals.widgets.inactive.bg_fill = c.accent_fill;
        style.visuals.widgets.inactive.weak_bg_fill = c.accent_fill;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1., c.accent_hover);
        style.visuals.widgets.inactive.fg_stroke = Stroke::new(1., c.on_accent);
        style.visuals.widgets.hovered.bg_fill = c.accent_hover;
        style.visuals.widgets.hovered.weak_bg_fill = c.accent_hover;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1., c.on_accent);
        style.visuals.widgets.hovered.fg_stroke = Stroke::new(1., c.on_accent);
        style.visuals.widgets.active.bg_fill = c.accent_hover;
        style.visuals.widgets.active.weak_bg_fill = c.accent_hover;
        style.visuals.widgets.active.fg_stroke = Stroke::new(1., c.on_accent);
        if let Some(icon) = icon {
            let font = egui::TextStyle::Button.resolve(ui.style());
            let galley = ui.fonts(|f| f.layout_no_wrap(label.into(), font, c.on_accent));
            let pad = ui.spacing().button_padding;
            let icon_w = 14.;
            let size = Vec2::new(
                pad.x * 2. + icon_w + 4. + galley.size().x,
                ui.spacing().interact_size.y.max(galley.size().y + pad.y * 2.),
            );
            let resp = ui.allocate_response(size, Sense::click());
            let vis = ui.style().interact(&resp);
            ui.painter().rect_filled(resp.rect, CORNER, vis.bg_fill);
            ui.painter().rect_stroke(resp.rect, CORNER, vis.bg_stroke, egui::StrokeKind::Inside);
            let icon_center = egui::pos2(resp.rect.left() + pad.x + icon_w * 0.5 - 1., resp.rect.center().y);
            icons::paint_icon(ui.painter(), icon_center, icon, vis.fg_stroke.color);
            let text_pos = egui::pos2(
                resp.rect.left() + pad.x + icon_w + 4.,
                resp.rect.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(text_pos, galley, vis.fg_stroke.color);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label));
            resp
        } else {
            ui.add(egui::Button::new(egui::RichText::new(label).color(c.on_accent)))
        }
    }).inner;
    if !enabled {
        if let Some(reason) = disabled_reason {
            return response.on_disabled_hover_text(reason);
        }
    }
    response
}

/// Danger-styled button for destructive actions (delete, clear, exit all).
pub(crate) fn danger_button(ui: &mut egui::Ui, enabled: bool, label: &str) -> egui::Response {
    let c = colors(ui.ctx());
    ui.add_enabled_ui(enabled, |ui| {
        let style = ui.style_mut();
        style.visuals.widgets.inactive.bg_fill = c.danger_fill;
        style.visuals.widgets.inactive.weak_bg_fill = c.danger_fill;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1., c.danger);
        style.visuals.widgets.inactive.fg_stroke = Stroke::new(1., c.danger);
        style.visuals.widgets.hovered.bg_fill = c.danger;
        style.visuals.widgets.hovered.weak_bg_fill = c.danger;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1., c.danger);
        style.visuals.widgets.hovered.fg_stroke = Stroke::new(1., c.on_accent);
        style.visuals.widgets.active.bg_fill = c.danger;
        style.visuals.widgets.active.fg_stroke = Stroke::new(1., c.on_accent);
        ui.button(label)
    }).inner
}

/// Button gated by a `Result<(), &str>` that automatically surfaces the disabled reason on hover.
pub(crate) fn gated_button(
    ui: &mut egui::Ui,
    label: &str,
    gate: Result<(), &str>,
    primary: bool,
    icon: Option<Icon>,
) -> egui::Response {
    match (primary, gate) {
        (true, Ok(())) => primary_action_button(ui, true, icon, label, None),
        (true, Err(reason)) => primary_action_button(ui, false, icon, label, Some(reason)),
        (false, Ok(())) => ui.button(label),
        (false, Err(reason)) => ui.add_enabled(false, egui::Button::new(label)).on_disabled_hover_text(reason),
    }
}

/// Unified toolbar toggle button (ghost/frameless when inactive, subtle selection tint + accent underline when active).
pub(crate) fn ghost_toggle(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let response = ui.selectable_label(selected, label);
    if selected {
        let c = colors(ui.ctx());
        let rect = response.rect;
        ui.painter().line_segment(
            [egui::pos2(rect.left() + 3., rect.bottom() - 1.), egui::pos2(rect.right() - 3., rect.bottom() - 1.)],
            Stroke::new(2., c.accent_hover),
        );
    }
    response
}

struct Palette {
    panel: Color32,
    window: Color32,
    input: Color32,
    faint: Color32,
    normal: Color32,
    hover: Color32,
    pressed: Color32,
    border: Color32,
    hover_border: Color32,
    accent: Color32,
    text: Color32,
    strong: Color32,
    weak: Color32,
    selection: Color32,
    selection_text: Color32,
    warning: Color32,
    error: Color32,
}

impl Palette {
    fn for_theme(name: &str) -> Self {
        let rgb = Color32::from_rgb;
        match name {
            "Light" => Self {
                panel: rgb(242, 245, 248), window: rgb(252, 253, 255),
                input: rgb(255, 255, 255), faint: rgb(232, 238, 244),
                normal: rgb(235, 240, 245), hover: rgb(219, 231, 240), pressed: rgb(200, 220, 232),
                border: rgb(169, 181, 194), hover_border: rgb(101, 136, 155), accent: rgb(16, 120, 147),
                text: rgb(43, 54, 67), strong: rgb(17, 34, 47), weak: rgb(105, 119, 134),
                selection: rgb(188, 226, 238), selection_text: rgb(13, 77, 100),
                warning: rgb(160, 86, 15), error: rgb(180, 42, 41),
            },
            "Night" => Self {
                // Red-only UI includes selection, cursor, links and status colors.
                // 夜间 UI 的选中、光标、链接及状态色全部使用红色，避免默认蓝色残留。
                panel: rgb(18, 0, 0), window: rgb(27, 0, 0),
                input: rgb(12, 0, 0), faint: rgb(32, 0, 0),
                normal: rgb(44, 0, 0), hover: rgb(67, 0, 0), pressed: rgb(80, 0, 0),
                border: rgb(83, 0, 0), hover_border: rgb(140, 0, 0), accent: rgb(225, 0, 0),
                text: rgb(215, 0, 0), strong: rgb(245, 0, 0), weak: rgb(145, 0, 0),
                selection: rgb(95, 0, 0), selection_text: rgb(255, 0, 0),
                warning: rgb(235, 0, 0), error: rgb(255, 0, 0),
            },
            _ => Self {
                panel: rgb(22, 25, 30), window: rgb(33, 38, 45),
                input: rgb(18, 21, 26), faint: rgb(36, 41, 49),
                normal: rgb(42, 48, 57), hover: rgb(54, 64, 76), pressed: rgb(31, 53, 66),
                border: rgb(62, 71, 83), hover_border: rgb(91, 120, 137), accent: rgb(71, 172, 195),
                text: rgb(212, 219, 228), strong: rgb(242, 247, 252), weak: rgb(145, 157, 172),
                selection: rgb(28, 88, 108), selection_text: rgb(215, 247, 255),
                warning: rgb(236, 175, 84), error: rgb(240, 113, 113),
            },
        }
    }
}

fn widget(fill: Color32, border: Color32, text: Color32) -> egui::style::WidgetVisuals {
    egui::style::WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1., border),
        corner_radius: CORNER,
        fg_stroke: Stroke::new(1., text),
        expansion: 0.,
    }
}

fn visuals(name: &str) -> egui::Visuals {
    let palette = Palette::for_theme(name);
    let mut visuals = if name == "Light" { egui::Visuals::light() } else { egui::Visuals::dark() };
    // Keep state-specific foregrounds: egui's `strong` changes color, not font weight.
    // 保留不同状态的前景色；egui 的 strong 只改变颜色，不改变字重。
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(palette.weak);
    visuals.widgets.noninteractive = widget(palette.window, palette.border, palette.text);
    visuals.widgets.inactive = widget(palette.normal, palette.border, palette.text);
    visuals.widgets.hovered = widget(palette.hover, palette.hover_border, palette.strong);
    visuals.widgets.active = widget(palette.pressed, palette.accent, palette.strong);
    visuals.widgets.open = widget(palette.pressed, palette.accent, palette.strong);
    visuals.selection.bg_fill = palette.selection;
    visuals.selection.stroke = Stroke::new(1., palette.selection_text);
    visuals.hyperlink_color = palette.accent;
    visuals.faint_bg_color = palette.faint;
    visuals.extreme_bg_color = palette.input;
    visuals.text_edit_bg_color = Some(palette.input);
    visuals.code_bg_color = palette.normal;
    visuals.warn_fg_color = palette.warning;
    visuals.error_fg_color = palette.error;
    visuals.text_cursor.stroke = Stroke::new(1., palette.accent);
    visuals.panel_fill = palette.panel;
    visuals.window_fill = palette.window;
    visuals.window_stroke = Stroke::new(1., palette.border);
    visuals.window_corner_radius = CORNER;
    visuals.menu_corner_radius = CORNER;
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 3], blur: 10, spread: 0,
        color: Color32::from_black_alpha(if name == "Light" { 28 } else { 70 }),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 2], blur: 7, spread: 0,
        color: Color32::from_black_alpha(if name == "Light" { 24 } else { 64 }),
    };
    visuals.button_frame = true;
    visuals.collapsing_header_frame = true;
    visuals
}

fn control_text_height(ctx: &egui::Context, style: &egui::Style) -> f32 {
    let font = egui::TextStyle::Body.resolve(style);
    ctx.fonts(|fonts| fonts.layout_no_wrap("Ag中文".into(), font.clone(), style.visuals.text_color()).size().y)
        .max(ctx.fonts(|fonts| fonts.row_height(&font))).ceil()
}

fn control_spacing(spacing: &mut egui::Spacing, text_height: f32) {
    spacing.button_padding = BUTTON_PADDING;
    spacing.interact_size.y = text_height + 2. * BUTTON_PADDING.y;
    spacing.icon_width = text_height;
    spacing.item_spacing.y = ROW_GAP;
}

/// Reuse measured glyph height so English and the existing CJK font align alike.
/// 按现有中英文字形测量高度，按钮、下拉箭头与数值框保持居中，不新增字体。
pub(crate) fn align_controls(ui: &mut egui::Ui) {
    let text_height = control_text_height(ui.ctx(), ui.style());
    control_spacing(ui.spacing_mut(), text_height);
}

/// Keep native menu rows frameless while sharing the regular control padding.
/// 保留原生菜单项的无框样式，同时采用普通控件的内边距与行间距。
pub(crate) fn menu_style(style: &mut egui::Style) {
    egui::containers::menu::menu_style(style);
    style.spacing.button_padding = BUTTON_PADDING;
    style.spacing.item_spacing = egui::vec2(6., ROW_GAP);
}

pub(crate) fn apply_theme(ctx: &egui::Context, name: &str) {
    let visuals = visuals(name);
    let theme_colors = ThemeColors::for_theme(name);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("fv-theme-colors"), theme_colors));
    let text_height = control_text_height(ctx, &ctx.style());
    ctx.set_theme(if name == "Light" { egui::Theme::Light } else { egui::Theme::Dark });
    // Explicit preferences cover both host styles, including a system-theme change.
    // 同步宿主的深浅两套样式，系统主题变化不会带回默认控件样式。
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.spacing.item_spacing.x = 6.;
        style.spacing.window_margin = egui::Margin::same(6);
        style.spacing.menu_margin = egui::Margin::same(5);
        control_spacing(&mut style.spacing, text_height);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_keep_the_same_control_geometry_and_distinct_states() {
        for name in ["Dark", "Light", "Night"] {
            let visuals = visuals(name);
            let theme = ThemeColors::for_theme(name);
            assert_ne!(theme.surface_canvas, theme.surface_panel);
            assert_ne!(theme.surface_panel, theme.surface_raised);
            for widget in [visuals.widgets.noninteractive, visuals.widgets.inactive,
                visuals.widgets.hovered, visuals.widgets.active, visuals.widgets.open] {
                assert_eq!(widget.corner_radius, CORNER);
                assert_eq!(widget.bg_stroke.width, 1.);
                assert_eq!(widget.expansion, 0.);
            }
            assert!(visuals.button_frame && visuals.collapsing_header_frame);
            assert_ne!(visuals.widgets.inactive.bg_fill, visuals.widgets.hovered.bg_fill);
            assert_ne!(visuals.widgets.hovered.bg_fill, visuals.widgets.active.bg_fill);
            assert_ne!(visuals.selection.bg_fill, visuals.widgets.active.bg_fill);
            assert_eq!(visuals.strong_text_color(), visuals.widgets.active.fg_stroke.color);
        }
    }

    #[test]
    fn night_replaces_default_blue_in_all_shared_ui_states() {
        let visuals = visuals("Night");
        let theme = ThemeColors::for_theme("Night");
        let mut colors = vec![visuals.text_color(), visuals.weak_text_color(),
            visuals.selection.bg_fill, visuals.selection.stroke.color, visuals.hyperlink_color,
            visuals.faint_bg_color, visuals.extreme_bg_color, visuals.text_edit_bg_color(),
            visuals.code_bg_color, visuals.warn_fg_color, visuals.error_fg_color,
            visuals.text_cursor.stroke.color, visuals.panel_fill, visuals.window_fill,
            visuals.window_stroke.color, visuals.window_shadow.color, visuals.popup_shadow.color,
            theme.surface_canvas, theme.surface_panel, theme.surface_raised, theme.border_subtle,
            theme.accent_fill, theme.accent_hover, theme.on_accent, theme.danger, theme.danger_fill,
            theme.success, theme.info, theme.brand, theme.histogram_bar, theme.histogram_marker,
            theme.overlay_accent, theme.empty_text, theme.warning, theme.error];
        for widget in [visuals.widgets.noninteractive, visuals.widgets.inactive,
            visuals.widgets.hovered, visuals.widgets.active, visuals.widgets.open] {
            colors.extend([widget.bg_fill, widget.weak_bg_fill, widget.bg_stroke.color, widget.fg_stroke.color]);
        }
        assert!(colors.into_iter().all(|color| color.g() == 0 && color.b() == 0));
    }
}
