//! Shared controls for the soft slate egui interface.
use crate::theme::{Palette, Tone};
use eframe::egui::{
    self, Align, CornerRadius, FontId, Frame, Label, Layout, Margin, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};

pub use crate::theme::ButtonKind;
use crate::theme::ActionState;

pub fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    let shown = Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(if p.macabre { 2 } else { 10 }))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            add(ui)
        });
    if p.macabre {
        crate::macabre::frame(ui.painter(), shown.response.rect, 28.0);
    }
    shown.inner
}

pub fn inset<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(p.card_inset)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            add(ui)
        })
        .inner
}

pub fn section_label(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        Label::new(RichText::new(text).font(crate::theme::semibold(11.5)).extra_letter_spacing(0.5).color(if p.macabre { p.accent } else { p.muted }))
            .selectable(false),
    );
}

pub fn heading(ui: &mut Ui, p: &Palette, text: &str, size: f32) {
    ui.add(
        Label::new(RichText::new(text).font(crate::theme::title(p, size)).color(p.text))
            .selectable(false),
    );
}

pub fn muted(ui: &mut Ui, p: &Palette, text: &str, size: f32) {
    ui.add(
        Label::new(RichText::new(text).font(crate::theme::regular(size)).color(p.muted))
            .selectable(false),
    );
}

pub fn mono(ui: &mut Ui, _p: &Palette, text: &str, color: egui::Color32) {
    ui.add(Label::new(RichText::new(text).size(12.0).monospace().color(color)).selectable(false));
}

pub fn divider(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.border_soft);
}

/// A small coloured dot, useful in tables and status lists.
pub fn dot(ui: &mut Ui, color: egui::Color32, diameter: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    ui.painter().circle_filled(rect.center(), diameter * 0.5, color);
    response
}

/// Static badges stay borderless, rounded and non-clickable.
pub fn status_badge(ui: &mut Ui, p: &Palette, text: &str, tone: Tone, with_dot: bool) -> Response {
    let (_, _, fg) = p.tone(tone);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(11.5), fg);
    let lead = if with_dot { 10.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + lead + 16.0, 21.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(11), fg.gamma_multiply(0.12));
    if with_dot {
        painter.circle_filled(rect.left_center() + Vec2::new(10.5, 0.0), 2.5, fg);
    }
    let pos = rect.left_center() + Vec2::new(8.0 + lead, -galley.size().y * 0.5);
    painter.galley_with_override_text_color(pos, galley, fg);
    response
}

pub fn pill(ui: &mut Ui, p: &Palette, text: &str, tone: Tone) -> Response {
    status_badge(ui, p, text, tone, false)
}

/// Space for a short trailing action in a message row.
pub const COMPACT_ACTION_WIDTH: f32 = 80.0;

#[derive(Clone, Copy)]
enum ButtonSize {
    Normal,
    Small,
    Compact,
}

/// Keep the painted bounds and hit area identical, including in right-to-left toolbars.
fn action(ui: &mut Ui, p: &Palette, label: &str, kind: ButtonKind, size: ButtonSize, enabled: bool) -> Response {
    let padding = ui.spacing().button_padding;
    let (font_size, pad, height) = match size {
        ButtonSize::Normal => (13.0, padding.x, 32.0),
        ButtonSize::Small => (12.0, padding.x - 2.0, 28.0),
        ButtonSize::Compact => (11.5, padding.x - 5.0, 24.0),
    };
    let large = matches!(size, ButtonSize::Normal);
    let (sign, pad) = match size {
        _ if !p.macabre => (0.0, pad),
        ButtonSize::Normal => (crate::macabre::sign_width(label), pad + crate::macabre::TORN_END),
        ButtonSize::Small => (crate::macabre::sign_width(label), pad),
        ButtonSize::Compact => (0.0, pad),
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), crate::theme::semibold(font_size), p.text);
    let size = Vec2::new((galley.size().x + sign + 2.0 * pad).max(height), height);
    let response = ui.add_enabled(enabled, |ui: &mut Ui| {
        ui.allocate_response(size, Sense::click())
    });
    let rect = ui.layout().align_size_within_rect(size, response.rect);
    let painter = ui.painter();
    if p.macabre {
        let color = crate::macabre::button(painter, p, rect, kind, large, &response);
        let words = rect.center() + Vec2::new(sign - galley.size().x, 0.0) * 0.5;
        if sign > 0.0 {
            crate::macabre::draw_sign(painter, label, words, response.enabled());
        }
        painter.galley_with_override_text_color(words - Vec2::new(0.0, galley.size().y * 0.5), galley, color);
    } else {
        let colors = p.action(kind, ActionState::of(&response));
        painter.rect_filled(rect, CornerRadius::same(6), colors.fill);
        painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, colors.border), StrokeKind::Inside);
        painter.galley_with_override_text_color(rect.center() - galley.size() * 0.5, galley, colors.text);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn button(ui: &mut Ui, p: &Palette, label: &str, kind: ButtonKind, enabled: bool) -> Response {
    action(ui, p, label, kind, ButtonSize::Normal, enabled)
}

pub fn small_button(ui: &mut Ui, p: &Palette, label: &str, kind: ButtonKind, enabled: bool) -> Response {
    action(ui, p, label, kind, ButtonSize::Small, enabled)
}

/// A box to tick, with its words.
pub fn checkbox(ui: &mut Ui, p: &Palette, on: &mut bool, text: RichText) -> Response {
    if p.macabre { crate::macabre::checkbox(ui, on, text) } else { ui.checkbox(on, text) }
}

/// Width that [`small_button`] will allocate for `label`, for aligning fixed rows. Not for one with a sign.
pub fn small_button_width(ui: &Ui, label: &str) -> f32 {
    let pad = (ui.spacing().button_padding.x - 2.0).max(0.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), crate::theme::semibold(12.0), egui::Color32::WHITE);
    (galley.size().x + 2.0 * pad).max(28.0)
}

pub fn link_button(ui: &mut Ui, p: &Palette, label: &str, enabled: bool) -> Response {
    action(ui, p, label, ButtonKind::Ghost, ButtonSize::Compact, enabled)
}

pub fn segment_button(ui: &mut Ui, p: &Palette, label: &str, count: Option<usize>, active: bool, enabled: bool) -> Response {
    let text = count.map_or_else(|| label.to_owned(), |n| format!("{label}  {n}"));
    let kind = if active { ButtonKind::Primary } else { ButtonKind::Secondary };
    small_button(ui, p, &text, kind, enabled)
}

pub fn mini_toggle(ui: &mut Ui, p: &Palette, label: &str, active: bool, enabled: bool) -> Response {
    let kind = if active { ButtonKind::Primary } else { ButtonKind::Secondary };
    action(ui, p, label, kind, ButtonSize::Compact, enabled)
}

pub fn chevron(ui: &mut Ui, p: &Palette, open: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let center = rect.center();
    let points = [(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)]
        .map(|(x, y)| center + if open { Vec2::new(-y, x) } else { Vec2::new(x, y) });
    ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.5_f32, p.muted)));
}

/// A full-width clickable table row with hover and selection washes.
pub fn table_row<R>(
    ui: &mut Ui,
    p: &Palette,
    id: impl std::hash::Hash,
    height: f32,
    selected: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> (Response, R) {
    let width = ui.available_width();
    let (rect, response) = ui
        .push_id(id, |ui| ui.allocate_exact_size(Vec2::new(width, height), Sense::click()))
        .inner;
    if selected || response.hovered() || response.is_pointer_button_down_on() {
        let state = ActionState::of(&response);
        let colors = p.action(if selected { ButtonKind::Primary } else { ButtonKind::Ghost }, state);
        ui.painter().rect_filled(rect, CornerRadius::same(6), crate::theme::mix(p.card, colors.fill, if p.cta.is_some() { 0.40 } else { 0.65 }));
        if selected {
            ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, colors.border), StrokeKind::Inside);
        }
    }
    let inner = rect.shrink2(Vec2::new(10.0, 0.0));
    let mut row = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    let content = add(&mut row);
    (response.on_hover_cursor(egui::CursorIcon::PointingHand), content)
}

/// A fixed-width cell inside a rightward table row.
pub fn cell<R>(ui: &mut Ui, width: f32, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
    child.shrink_clip_rect(rect);
    add(&mut child)
}

pub fn stack<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(Vec2::new(width, 34.0), Layout::top_down(Align::Min), |ui| {
        ui.set_max_width(width);
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui)
    })
    .inner
}

/// Text over one or more lines, `width` wide, beside something else in a row. `Ui::add_sized` justifies its text:
/// each line but the last was spread over the whole width, letter by letter.
pub fn wrapped_text(ui: &mut Ui, width: f32, text: RichText) -> Response {
    ui.allocate_ui_with_layout(Vec2::new(width, 18.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(Label::new(text).wrap().selectable(false))
    })
    .inner
}

/// The words in an empty field. In the colour of the text they look like something that was typed in.
pub fn hint(p: &Palette, text: &str) -> RichText {
    RichText::new(text).color(p.dim)
}

/// A notice banner with a dismiss link. Returns true when the dismiss link was clicked.
pub fn notice_banner(ui: &mut Ui, p: &Palette, text: &str, tone: Tone) -> bool {
    let (fill, line, fg) = p.tone(tone);
    let mut dismiss = false;
    // Solid: a background image behind it made the text unreadable.
    Frame::new()
        .fill(crate::theme::over(fill, p.canvas))
        .stroke(Stroke::new(1.0_f32, line))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.horizontal(|ui| {
                if p.macabre { crate::macabre::badge(ui, tone); }
                let wrap_width = (ui.available_width() - COMPACT_ACTION_WIDTH - ui.spacing().item_spacing.x).max(120.0);
                wrapped_text(ui, wrap_width, RichText::new(text).size(12.5).color(fg));
                if ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    link_button(ui, p, "Dismiss", true).clicked()
                }).inner {
                    dismiss = true;
                }
            });
        });
    dismiss
}

pub fn empty_state(ui: &mut Ui, p: &Palette, title: &str, copy: &str) {
    Frame::new()
        .fill(p.card_inset)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(16, 18))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.vertical_centered(|ui| {
                if p.macabre {
                    crate::macabre::emblem(ui, title);
                }
                ui.add(Label::new(RichText::new(title).size(14.0).color(p.text)).selectable(false));
                ui.add_space(2.0);
                ui.add(Label::new(RichText::new(copy).size(12.5).color(p.muted)).wrap().selectable(false));
            });
        });
}

/// Draws a square-ish icon with simple strokes in the current palette.
pub fn nav_icon(ui: &mut Ui, p: &Palette, icon: NavIcon, color: egui::Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    if p.macabre {
        crate::macabre::nav_icon(ui.painter(), icon, rect, color != p.dim);
        return response;
    }
    let painter = ui.painter();
    let stroke = Stroke::new(1.5_f32, color);
    let r = rect.shrink(2.0);
    match icon {
        NavIcon::Benchmarks => {
            for (i, frac) in [0.45_f32, 0.85, 0.62].iter().enumerate() {
                let x = r.left() + 1.5 + i as f32 * 4.5;
                let top = r.bottom() - r.height() * frac;
                painter.line_segment([egui::pos2(x, r.bottom() - 2.0), egui::pos2(x, top)], Stroke::new(2.2_f32, color));
            }
        }
        NavIcon::Builds => {
            let body = egui::Rect::from_min_max(egui::pos2(r.left() + 1.0, r.top() + 4.0), egui::pos2(r.right() - 1.0, r.bottom() - 1.0));
            painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.line_segment([egui::pos2(r.left() + 2.0, r.top() + 4.0), egui::pos2(r.left() + 5.0, r.top() + 2.0)], stroke);
            painter.line_segment([egui::pos2(r.left() + 5.0, r.top() + 2.0), egui::pos2(r.left() + 8.0, r.top() + 2.0)], stroke);
        }
        NavIcon::Kit => {
            let c = r.center();
            let pts = [
                egui::pos2(c.x, r.top() + 0.5),
                egui::pos2(r.right() - 1.0, r.top() + 5.0),
                egui::pos2(r.right() - 1.0, r.bottom() - 5.0),
                egui::pos2(c.x, r.bottom() - 0.5),
                egui::pos2(r.left() + 1.0, r.bottom() - 5.0),
                egui::pos2(r.left() + 1.0, r.top() + 5.0),
            ];
            painter.line_segment([pts[0], pts[1]], stroke);
            painter.line_segment([pts[1], pts[2]], stroke);
            painter.line_segment([pts[2], pts[3]], stroke);
            painter.line_segment([pts[3], pts[4]], stroke);
            painter.line_segment([pts[4], pts[5]], stroke);
            painter.line_segment([pts[5], pts[0]], stroke);
            painter.line_segment([pts[5], egui::pos2(c.x, r.top() + 7.0)], Stroke::new(1.2_f32, color));
            painter.line_segment([pts[1], egui::pos2(c.x, r.top() + 7.0)], Stroke::new(1.2_f32, color));
            painter.line_segment([egui::pos2(c.x, r.top() + 7.0), pts[3]], Stroke::new(1.2_f32, color));
        }
        NavIcon::Results => {
            painter.line_segment([egui::pos2(r.left() + 1.0, r.bottom() - 1.0), egui::pos2(r.right() - 1.0, r.bottom() - 1.0)], stroke);
            let bars = [(r.left() + 3.0, r.bottom() - 5.0), (r.left() + 7.5, r.bottom() - 10.0), (r.left() + 12.0, r.bottom() - 14.0)];
            for (x, top) in bars {
                painter.line_segment([egui::pos2(x, r.bottom() - 1.0), egui::pos2(x, top)], Stroke::new(2.4_f32, color));
            }
        }
        NavIcon::Tools => {
            let body = egui::Rect::from_min_max(egui::pos2(r.left() + 0.5, r.top() + 2.5), egui::pos2(r.right() - 0.5, r.bottom() - 2.5));
            painter.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.line_segment([egui::pos2(r.left() + 4.0, r.top() + 6.5), egui::pos2(r.left() + 7.0, r.center().y)], Stroke::new(1.3_f32, color));
            painter.line_segment([egui::pos2(r.left() + 7.0, r.center().y), egui::pos2(r.left() + 4.0, r.bottom() - 4.5)], Stroke::new(1.3_f32, color));
            painter.line_segment([egui::pos2(r.right() - 7.0, r.bottom() - 4.8), egui::pos2(r.right() - 3.2, r.bottom() - 4.8)], Stroke::new(1.3_f32, color));
        }
        NavIcon::Settings => {
            for (i, frac) in [0.25_f32, 0.55, 0.78].iter().enumerate() {
                let y = r.top() + r.height() * frac;
                painter.line_segment([egui::pos2(r.left() + 1.0, y), egui::pos2(r.right() - 1.0, y)], stroke);
                let knob_x = if i == 1 { r.left() + r.width() * 0.68 } else { r.left() + r.width() * 0.32 };
                painter.circle_filled(egui::pos2(knob_x, y), 2.0, color);
            }
        }
    }
    response
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavIcon {
    Benchmarks,
    Builds,
    Kit,
    Results,
    Tools,
    Settings,
}

/// Horizontal track with a stack of coloured shares. Used by CPU / GPU limited bars.
pub fn share_bar(ui: &mut Ui, p: &Palette, width: f32, height: f32, shares: &[(f32, egui::Color32)]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(20.0), height), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(4), p.card_inset);
    let mut cursor = rect.left();
    for (percent, color) in shares {
        let w = (percent.clamp(0.0, 100.0) / 100.0) * rect.width();
        if w <= 0.1 {
            continue;
        }
        let seg = egui::Rect::from_min_max(egui::pos2(cursor, rect.top()), egui::pos2((cursor + w).min(rect.right()), rect.bottom()));
        ui.painter().rect_filled(seg, CornerRadius::same(2), *color);
        cursor += w;
        if cursor >= rect.right() {
            break;
        }
    }
    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0_f32, p.border_soft), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, CursorIcon, Event, RawInput};

    #[test]
    fn compact_actions_fit_their_table_cells() {
        let ctx = Context::default();
        let p = Palette::soft_dark();
        crate::theme::setup_fonts(&ctx);
        crate::theme::apply_style(&ctx, &p);
        let _ = ctx.run(RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let a = mini_toggle(ui, &p, "A", true, true);
                    let b = mini_toggle(ui, &p, "B", false, true);
                    assert!(b.rect.right() - a.rect.left() <= 66.0);
                });
                for label in ["Show full", "Show less", "Dismiss"] {
                    assert!(link_button(ui, &p, label, true).rect.width() <= COMPACT_ACTION_WIDTH);
                }
            });
        });
    }

    #[test]
    fn a_notice_of_several_lines_is_not_spread() {
        let ctx = Context::default();
        let p = Palette::soft_dark();
        crate::theme::setup_fonts(&ctx);
        crate::theme::apply_style(&ctx, &p);
        let text = format!("Freecam flight complete. Results ZIP: C:\\{}.zip", "a-long-folder-name\\".repeat(12));
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(700.0, 300.0)));
        let output = ctx.run(RawInput { screen_rect, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| notice_banner(ui, &p, &text, Tone::Green));
        });
        let drawn = output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.clone()),
            _ => None,
        });
        let drawn = drawn.expect("the notice is drawn");
        assert!(drawn.rows.len() > 1);
        assert!(!drawn.job.justify);
    }

    #[test]
    fn only_enabled_actions_request_a_hand() {
        let ctx = Context::default();
        let palette = Palette::soft_dark();
        crate::theme::setup_fonts(&ctx);
        crate::theme::apply_style(&ctx, &palette);
        let frame = |events| {
            let mut centers = Vec::new();
            let output = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let actions = [
                        button(ui, &palette, "Build", ButtonKind::Primary, true),
                        link_button(ui, &palette, "View Results", true),
                        mini_toggle(ui, &palette, "A", true, true),
                        segment_button(ui, &palette, "Flights", None, false, true),
                        small_button(ui, &palette, "Abort", ButtonKind::Danger, false),
                        pill(ui, &palette, "Installed", Tone::Green),
                    ];
                    assert!(!actions[4].enabled());
                    assert!(!actions[5].sense.senses_click());
                    centers = actions.map(|r| r.rect.center()).to_vec();
                });
            });
            (centers, output.platform_output.cursor_icon)
        };
        let (centers, _) = frame(vec![]);
        for (i, pos) in centers.into_iter().enumerate() {
            let (_, cursor) = frame(vec![Event::PointerMoved(pos)]);
            assert_eq!(cursor == CursorIcon::PointingHand, i < 4, "control {i}");
        }
    }
}
