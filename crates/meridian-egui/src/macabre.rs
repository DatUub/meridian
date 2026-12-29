//! The artwork of the Crimson Macabre theme. A theme file with `"style": "macabre"` turns it on; the skull and the wax
//! seal are the app's own mark and show in every theme.
use crate::theme::{self, ActionState, ButtonKind, Palette};
use crate::widgets::NavIcon;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, Context, CornerRadius, Id, Mesh, Painter, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use std::sync::Arc;

/// Where a picture is in the sheet: left, top, width and height in its pixels.
type Place = [f32; 4];

const BADGE: Place = [2.0, 262.0, 128.0, 128.0];
const BARS: Place = [134.0, 394.0, 128.0, 128.0];
const BIRD: Place = [522.0, 2.0, 256.0, 256.0];
const BLACK_BAR: Place = [2.0, 732.0, 320.0, 64.0];
const BLINDFOLD: Place = [262.0, 2.0, 256.0, 256.0];
const BOLT: Place = [1322.0, 262.0, 128.0, 128.0];
const CANDLE: Place = [662.0, 394.0, 96.0, 124.0];
const CHECK: Place = [205.0, 868.0, 36.0, 36.0];
const CORNER: Place = [266.0, 394.0, 128.0, 128.0];
const CROWN: Place = [782.0, 2.0, 256.0, 256.0];
const DIAL: Place = [398.0, 394.0, 128.0, 128.0];
const DIVIDER: Place = [2.0, 868.0, 199.0, 38.0];
const DRIVE: Place = [1058.0, 262.0, 128.0, 128.0];
const FILL: Place = [445.0, 868.0, 434.0, 17.0];
const GAUGE: Place = [1454.0, 262.0, 128.0, 128.0];
const GEAR: Place = [2.0, 394.0, 128.0, 128.0];
const GRAPH: Place = [1586.0, 262.0, 128.0, 128.0];
const GRAPHICS: Place = [794.0, 262.0, 128.0, 128.0];
const LINE_COPY: Place = [822.0, 800.0, 56.0, 56.0];
const LINE_CROSS: Place = [402.0, 800.0, 56.0, 56.0];
const LINE_EXPORT: Place = [642.0, 800.0, 56.0, 56.0];
const LINE_FOLDER: Place = [762.0, 800.0, 56.0, 56.0];
const LINE_IMPORT: Place = [702.0, 800.0, 56.0, 56.0];
const LINE_INFO: Place = [1002.0, 800.0, 56.0, 56.0];
const LINE_PAUSE: Place = [1622.0, 664.0, 56.0, 56.0];
const LINE_PLAY: Place = [1620.0, 2.0, 56.0, 56.0];
const LINE_PLUS: Place = [522.0, 800.0, 56.0, 56.0];
const LINE_REFRESH: Place = [882.0, 800.0, 56.0, 56.0];
const LINE_SAVE: Place = [582.0, 800.0, 56.0, 56.0];
const LINE_SLIDERS: Place = [942.0, 800.0, 56.0, 56.0];
const LINE_STOP: Place = [1622.0, 596.0, 56.0, 56.0];
const LINE_TICK: Place = [462.0, 800.0, 56.0, 56.0];
const LINE_UNDO: Place = [1622.0, 732.0, 56.0, 56.0];
const LOGO: Place = [1042.0, 2.0, 400.0, 210.0];
const MEMORY: Place = [926.0, 262.0, 128.0, 128.0];
const NEEDLE: Place = [530.0, 394.0, 128.0, 128.0];
const PANEL: Place = [2.0, 800.0, 96.0, 64.0];
const PROCESSOR: Place = [662.0, 262.0, 128.0, 128.0];
const PROGRESS: Place = [1062.0, 800.0, 512.0, 40.0];
const RAIL_ACROSS: Place = [1578.0, 800.0, 128.0, 20.0];
const RAIL_DOWN: Place = [1596.0, 2.0, 20.0, 128.0];
const RAVEN: Place = [2.0, 526.0, 66.0, 66.0];
const RED_BAR: Place = [2.0, 664.0, 320.0, 64.0];
const RUN: Place = [2.0, 596.0, 320.0, 64.0];
const SCREEN: Place = [1190.0, 262.0, 128.0, 128.0];
const SEAL: Place = [1446.0, 2.0, 146.0, 161.0];
const TEETH: Place = [2.0, 2.0, 256.0, 256.0];

/// The pictures of one part stand beside each other in the sheet, this many pixels apart.
const GAP: f32 = 4.0;
const RAVENS: usize = 24;
const CANDLES: usize = 10;

/// One of the pictures of a part. Those of a button: at rest, under the mouse, pressed, with the keyboard, disabled.
fn nth(mut place: Place, frame: usize) -> Place {
    place[0] += (place[2] + GAP) * frame as f32;
    place
}

fn frame_of(response: &Response) -> usize {
    match ActionState::of(response) {
        ActionState::Disabled => 4,
        ActionState::Pressed => 2,
        _ if response.has_focus() => 3,
        ActionState::Hover => 1,
        ActionState::Rest => 0,
    }
}

struct Art {
    sheet: TextureHandle,
}

fn picture(bytes: &[u8]) -> ColorImage {
    let pixels = image::load_from_memory(bytes).expect("a picture of the app").to_rgba8();
    ColorImage::from_rgba_unmultiplied([pixels.width() as usize, pixels.height() as usize], &pixels)
}

fn load(ctx: &Context, name: &str, bytes: &[u8]) -> TextureHandle {
    // Most pictures are drawn at a third of their size.
    let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
    ctx.load_texture(name, picture(bytes), options)
}

fn art(ctx: &Context) -> Arc<Art> {
    let id = Id::new("macabre_art");
    if let Some(art) = ctx.data(|data| data.get_temp::<Arc<Art>>(id)) {
        return art;
    }
    let art = Arc::new(Art {
        sheet: load(ctx, "macabre_sheet", include_bytes!("../art/sprites.webp")),
    });
    ctx.data_mut(|data| data.insert_temp(id, art.clone()));
    art
}

/// The large paintings. Only the one that is seen is in the memory: `slot` holds the last one that was drawn there.
fn painting(ctx: &Context, slot: &'static str, name: &'static str) -> TextureHandle {
    let id = Id::new(slot);
    if let Some((now, texture)) = ctx.data(|data| data.get_temp::<(&'static str, TextureHandle)>(id)) {
        if now == name { return texture; }
    }
    let bytes: &[u8] = match name {
        "ready" => include_bytes!("../art/hero-ready.webp"),
        "running" => include_bytes!("../art/hero-running.webp"),
        "bird" => include_bytes!("../art/page-bird.webp"),
        "crown" => include_bytes!("../art/page-crown.webp"),
        "teeth" => include_bytes!("../art/page-teeth.webp"),
        "key" => include_bytes!("../art/page-key.webp"),
        _ => include_bytes!("../art/banner.webp"),
    };
    let texture = load(ctx, name, bytes);
    ctx.data_mut(|data| data.insert_temp(id, (name, texture.clone())));
    texture
}

fn uv(sheet: &TextureHandle, [left, top, width, height]: Place) -> Rect {
    let [w, h] = sheet.size().map(|side| side as f32);
    Rect::from_min_max(pos2(left / w, top / h), pos2((left + width) / w, (top + height) / h))
}

/// Draws a picture of the sheet as large as it fits into `rect`, in its middle.
fn draw(painter: &Painter, place: Place, rect: Rect, tint: Color32) {
    let art = art(painter.ctx());
    let size = vec2(place[2], place[3]);
    let size = size * (rect.size() / size).min_elem();
    painter.image(art.sheet.id(), Rect::from_center_size(rect.center(), size), uv(&art.sheet, place), tint);
}

/// Draws a picture over `rect` with its edges in their own shape: only the middle is stretched. `edge` is how wide and
/// high they are in pixels of the sheet, `scale` how large a pixel is drawn.
fn stretch(painter: &Painter, place: Place, rect: Rect, edge: Vec2, scale: f32, tint: Color32) {
    let art = art(painter.ctx());
    let edge_drawn = (edge * scale).min(rect.size() * 0.5);
    let across = [(0.0, edge.x), (edge.x, place[2] - edge.x), (place[2] - edge.x, place[2])];
    let down = [(0.0, edge.y), (edge.y, place[3] - edge.y), (place[3] - edge.y, place[3])];
    let x = [rect.left(), rect.left() + edge_drawn.x, rect.right() - edge_drawn.x, rect.right()];
    let y = [rect.top(), rect.top() + edge_drawn.y, rect.bottom() - edge_drawn.y, rect.bottom()];
    let mut mesh = Mesh::with_texture(art.sheet.id());
    for (row, (top, bottom)) in down.into_iter().enumerate().filter(|(_, (top, bottom))| bottom > top) {
        for (column, (left, right)) in across.into_iter().enumerate() {
            let part = uv(&art.sheet, [place[0] + left, place[1] + top, right - left, bottom - top]);
            let to = Rect::from_min_max(pos2(x[column], y[row]), pos2(x[column + 1], y[row + 1]));
            mesh.add_rect_with_uv(to, part, tint);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// A bar of torn paint over `rect`. In the sheet it has a margin for its glow.
fn torn_bar(painter: &Painter, place: Place, rect: Rect) {
    let scale = rect.height() / 53.0;
    let rect = rect.expand2(vec2(8.0, 5.5) * scale);
    // Its middle takes the whole height: only the width is stretched.
    stretch(painter, place, rect, vec2(64.0, place[3] * 0.5), scale, Color32::WHITE);
}

/// The bar behind an item of the menu that is open or under the mouse.
pub fn nav_bar(painter: &Painter, rect: Rect, active: bool, response: &Response) {
    torn_bar(painter, nth(if active { RED_BAR } else { BLACK_BAR }, frame_of(response)), rect.expand2(vec2(3.0, 0.0)));
}

/// Paints a button and says in which colour its words are. A large one is a torn bar, a small one a plate with cut corners.
pub fn button(painter: &Painter, p: &Palette, rect: Rect, kind: ButtonKind, large: bool, response: &Response) -> Color32 {
    let state = ActionState::of(response);
    let red = matches!(kind, ButtonKind::Primary | ButtonKind::Danger);
    if large {
        torn_bar(painter, nth(if red { RED_BAR } else { BLACK_BAR }, frame_of(response)), rect);
    } else {
        let plate = match (kind, state) {
            (_, ActionState::Disabled) => 3,
            (ButtonKind::Primary, _) | (ButtonKind::Danger, ActionState::Hover | ActionState::Pressed) => 2,
            (_, ActionState::Hover) => 1,
            _ => 0,
        };
        // In the sheet a plate has a margin of three pixels.
        let scale = 0.55;
        let place = rect.expand(3.0 * scale);
        let tint = if state == ActionState::Pressed { Color32::from_gray(185) } else { Color32::WHITE };
        stretch(painter, nth(PANEL, plate), place, vec2(18.0, 18.0), scale, tint);
        if plate == 2 && state == ActionState::Hover {
            stretch(painter, nth(PANEL, plate), place, vec2(18.0, 18.0), scale, Color32::from_gray(150).additive());
        }
        if response.has_focus() {
            let ring = Stroke::new(1.0_f32, p.accent_text);
            painter.rect_stroke(rect.expand(1.5), CornerRadius::same(2), ring, StrokeKind::Outside);
        }
    }
    match state {
        ActionState::Disabled => theme::mix(p.card, p.muted, 0.6),
        _ if kind == ButtonKind::Danger && !large => p.action(kind, state).text,
        _ => p.text,
    }
}

/// How much width the torn ends of a large button take at each side.
pub const TORN_END: f32 = 12.0;

/// The sign before the words of a button that does one of these things.
fn sign(label: &str) -> Option<Place> {
    Some(match label {
        "Start Flight" | "Run Queue" | "Run Selected" | "Resume" => LINE_PLAY,
        "Abort" | "Stop" => LINE_STOP,
        "Pause" => LINE_PAUSE,
        "Refresh" | "Check for newer version" => LINE_REFRESH,
        "Revert" | "Retry" => LINE_UNDO,
        "Save settings" | "Save changes" | "Save" => LINE_SAVE,
        "Export CSV" => LINE_EXPORT,
        "Import ZIP" | "Import Local" | "Import..." => LINE_IMPORT,
        "Edit build" | "Open kit settings" => LINE_SLIDERS,
        "Open Builds" | "Open Build Browser" => LINE_FOLDER,
        "Add kit" => LINE_PLUS,
        "Copy" => LINE_COPY,
        "Cancel" => LINE_CROSS,
        "Confirm remove" | "Confirm delete" | "Confirm discard" => LINE_TICK,
        _ => return None,
    })
}

const SIGN: f32 = 15.0;

/// The width of the sign of this button with the space after it. Nothing for one without.
pub fn sign_width(label: &str) -> f32 {
    if sign(label).is_some() { SIGN + 4.0 } else { 0.0 }
}

/// Draws the sign of this button at the left of its words, which begin at `words`.
pub fn draw_sign(painter: &Painter, label: &str, words: egui::Pos2, enabled: bool) {
    let Some(place) = sign(label) else { return };
    let rect = Rect::from_center_size(words - vec2(4.0 + SIGN * 0.5, 0.0), Vec2::splat(SIGN));
    draw(painter, place, rect, Color32::from_white_alpha(if enabled { 235 } else { 90 }));
}

/// A box to tick, with its words.
pub fn checkbox(ui: &mut Ui, on: &mut bool, text: RichText) -> Response {
    let room = ui.available_width() - 26.0;
    let words = egui::WidgetText::from(text).into_galley(ui, None, room.max(40.0), egui::TextStyle::Button);
    let size = vec2(26.0 + words.size().x, words.size().y.max(22.0));
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let look = if !response.enabled() { 4 } else if response.hovered() || response.has_focus() { 2 } else { 0 };
    let square = Rect::from_center_size(pos2(rect.left() + 10.0, rect.center().y), Vec2::splat(20.0));
    draw(ui.painter(), nth(CHECK, look + usize::from(*on)), square, Color32::WHITE);
    let color = ui.visuals().text_color();
    ui.painter().galley(pos2(rect.left() + 26.0, rect.center().y - words.size().y * 0.5), words.clone(), color);
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, words.text()));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The round sign before a message.
pub fn badge(ui: &mut Ui, tone: theme::Tone) {
    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    let place = match tone {
        theme::Tone::Green => nth(BADGE, 2),
        theme::Tone::Amber => nth(BADGE, 3),
        theme::Tone::Red => nth(BADGE, 4),
        _ => LINE_INFO,
    };
    draw(ui.painter(), place, rect.expand(1.0), Color32::WHITE);
}

/// The painting behind a page, faint in its lower right corner. The cards cover it, so it never lies behind small text.
/// The Benchmarks page has a painting of its own.
pub fn backdrop(painter: &Painter, rect: Rect, icon: NavIcon) {
    // With the part of the page's height that it may take: about what the cards leave free.
    let (name, high) = match icon {
        NavIcon::Benchmarks => return,
        NavIcon::Builds => ("bird", 0.36),
        NavIcon::Results => ("crown", 0.6),
        NavIcon::Tools => ("teeth", 0.5),
        NavIcon::Kit | NavIcon::Settings => ("key", 0.6),
    };
    let texture = painting(painter.ctx(), "macabre_page", name);
    let size = texture.size_vec2();
    let size = size * (rect.size() * vec2(0.95, high) / size).min_elem();
    let place = Rect::from_min_size(rect.max - size, size);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    // Its dark parts are black. Added to the colour below, they vanish.
    painter.image(texture.id(), place, whole, Color32::from_gray(170).additive());
}

/// The round picture above the words of a list without entries.
pub fn emblem(ui: &mut Ui, title: &str) {
    let place = if title.starts_with("Nothing matches") || title.starts_with("No completed") { BLINDFOLD }
        else if title.contains("flights yet") { BIRD }
        else if title.contains("runs yet") { CROWN }
        else { TEETH };
    let (rect, _) = ui.allocate_exact_size(vec2(112.0, 112.0), Sense::hover());
    draw(ui.painter(), place, rect, Color32::WHITE);
}

/// The brass frame around a card. It lies in the card's margin, so it is drawn over it.
pub fn frame(painter: &Painter, rect: Rect, corner: f32) {
    let corner = corner.min(rect.width() * 0.5).min(rect.height() * 0.5);
    if corner < 8.0 {
        return;
    }
    let art = art(painter.ctx());
    let mut mesh = Mesh::with_texture(art.sheet.id());
    let mut add = |place: Place, left: f32, top: f32, size: Vec2, flip_x: bool, flip_y: bool| {
        let mut part = uv(&art.sheet, place);
        if flip_x { std::mem::swap(&mut part.min.x, &mut part.max.x); }
        if flip_y { std::mem::swap(&mut part.min.y, &mut part.max.y); }
        mesh.add_rect_with_uv(Rect::from_min_size(pos2(left, top), size), part, Color32::WHITE);
    };
    let rail = corner * RAIL_ACROSS[3] / CORNER[3];
    let across = vec2(rect.width() - 2.0 * corner, rail);
    let down = vec2(rail, rect.height() - 2.0 * corner);
    add(RAIL_ACROSS, rect.left() + corner, rect.top(), across, false, false);
    add(RAIL_ACROSS, rect.left() + corner, rect.bottom() - rail, across, false, true);
    add(RAIL_DOWN, rect.left(), rect.top() + corner, down, false, false);
    add(RAIL_DOWN, rect.right() - rail, rect.top() + corner, down, true, false);
    let (right, bottom) = (rect.right() - corner, rect.bottom() - corner);
    for (left, top, flip_x, flip_y) in [
        (rect.left(), rect.top(), false, false),
        (right, rect.top(), true, false),
        (rect.left(), bottom, false, true),
        (right, bottom, true, true),
    ] {
        add(CORNER, left, top, Vec2::splat(corner), flip_x, flip_y);
    }
    painter.add(Shape::mesh(mesh));
}

fn still_id() -> Id {
    Id::new("macabre_still")
}

/// Says for this frame whether pictures may move. They never do while something runs: a window that draws itself again
/// nine times a second takes time from the game that is measured.
pub fn allow_motion(ctx: &Context, allowed: bool) {
    ctx.data_mut(|data| data.insert_temp(still_id(), !allowed));
}

/// Which picture of a moving part to show now, and asks for the next one. The first one while nothing may move.
fn step(ctx: &Context, per_second: f64, count: usize) -> usize {
    if ctx.data(|data| data.get_temp::<bool>(still_id())).unwrap_or(true) {
        return 0;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(1.0 / per_second));
    (ctx.input(|i| i.time) * per_second) as usize % count
}

fn line(ui: &mut Ui, text: &str, font: egui::FontId, color: Color32, spacing: f32) {
    ui.add(egui::Label::new(RichText::new(text).font(font).color(color).extra_letter_spacing(spacing)).selectable(false));
}

/// The name of the app at the top of the sidebar. `room` is the height that the skull above it may take.
pub fn wordmark(ui: &mut Ui, p: &Palette, room: f32) {
    if !p.macabre {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(32.0, 35.0), Sense::hover());
            draw(ui.painter(), SEAL, rect, Color32::WHITE);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                line(ui, "MACABRE", theme::semibold(16.0), p.text, 1.4);
                line(ui, "BENCH TOOL", theme::semibold(10.5), p.muted, 1.6);
            });
        });
        return;
    }
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let height = room.min(92.0).min(ui.available_width() * LOGO[3] / LOGO[2]);
        if height >= 36.0 {
            let (rect, _) = ui.allocate_exact_size(vec2(height * LOGO[2] / LOGO[3], height), Sense::hover());
            draw(ui.painter(), LOGO, rect, Color32::WHITE);
        }
        line(ui, "MACABRE", theme::title(p, 23.0), p.accent_text, 2.6);
        line(ui, "BENCH TOOL", theme::title(p, 11.5), p.muted, 3.4);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        draw(ui.painter(), DIVIDER, rect, Color32::WHITE);
    });
}

fn nav_place(icon: NavIcon) -> Place {
    match icon {
        NavIcon::Benchmarks => GAUGE,
        NavIcon::Builds => DRIVE,
        NavIcon::Kit => GRAPH,
        NavIcon::Results => BARS,
        NavIcon::Tools => BOLT,
        NavIcon::Settings => GEAR,
    }
}

pub fn nav_icon(painter: &Painter, icon: NavIcon, rect: Rect, bright: bool) {
    draw(painter, nav_place(icon), rect.expand(4.0), Color32::from_white_alpha(if bright { 255 } else { 225 }));
}

/// The icon of one part of the PC, by its label on the Benchmarks page.
pub fn part_icon(ui: &mut Ui, label: &str) {
    let place = match label {
        "PROCESSOR" => PROCESSOR,
        "GRAPHICS" => GRAPHICS,
        "MEMORY" => MEMORY,
        _ => SCREEN,
    };
    let (rect, _) = ui.allocate_exact_size(vec2(28.0, 20.0), Sense::hover());
    draw(ui.painter(), place, rect.expand2(vec2(1.0, 5.0)), Color32::WHITE);
}

/// The candle beside the status in the sidebar.
pub fn candle(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 26.0), Sense::hover());
    draw(ui.painter(), nth(CANDLE, step(ui.ctx(), 9.0, CANDLES)), rect.expand(3.0), Color32::WHITE);
}

/// The sign before the live status. While something runs, the spark goes around the raven with each new status, once a
/// second: no picture is drawn only for it.
pub fn live_sign(ui: &mut Ui, running: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(30.0, 28.0), Sense::hover());
    let place = if running { nth(RAVEN, ui.input(|i| i.time) as usize % RAVENS) } else { nth(BADGE, 0) };
    draw(ui.painter(), place, rect.expand(if running { 4.0 } else { 1.0 }), Color32::WHITE);
}

/// The dial turns from here to the same angle on the other side.
const DIAL_TURN: f32 = 130.0;
/// The frame rate at the end of the dial.
const DIAL_END: f32 = 120.0;

fn needle_angle(fps: f32) -> f32 {
    ((fps / DIAL_END).clamp(0.0, 1.0) * 2.0 - 1.0) * DIAL_TURN.to_radians()
}

/// The dial of the frame rate.
fn dial(painter: &Painter, p: &Palette, center: egui::Pos2, size: f32, fps: Option<f32>) {
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    draw(painter, DIAL, rect, Color32::WHITE);
    let art = art(painter.ctx());
    let mut needle = Mesh::with_texture(art.sheet.id());
    needle.add_rect_with_uv(rect, uv(&art.sheet, NEEDLE), Color32::WHITE);
    needle.rotate(egui::emath::Rot2::from_angle(needle_angle(fps.unwrap_or(0.0))), center);
    painter.add(Shape::mesh(needle));
    let words = fps.map_or_else(|| "-".to_string(), |fps| format!("{fps:.0}"));
    painter.text(center + vec2(0.0, size * 0.215), Align2::CENTER_CENTER, words, theme::title(p, size * 0.135), p.text);
    painter.text(center + vec2(0.0, size * 0.385), Align2::CENTER_CENTER, "FPS", theme::semibold(size * 0.065), p.muted);
}

/// The bar that fills up during a run. Without a number it stays empty.
fn progress(painter: &Painter, left_top: egui::Pos2, width: f32, done: Option<f32>) {
    let scale = width / PROGRESS[2];
    let rect = Rect::from_min_size(left_top, vec2(width, PROGRESS[3] * scale));
    draw(painter, PROGRESS, rect, Color32::WHITE);
    let done = done.unwrap_or(0.0).clamp(0.0, 1.0);
    if done <= 0.0 { return; }
    let art = art(painter.ctx());
    let mut part = FILL;
    part[2] *= done;
    let fill = Rect::from_min_size(left_top + vec2(39.0, 11.0) * scale, vec2(part[2], part[3]) * scale);
    painter.image(art.sheet.id(), fill, uv(&art.sheet, part), Color32::WHITE);
    let tip = Rect::from_min_max(pos2(fill.right() - 1.5, fill.top()), fill.right_bottom());
    painter.rect_filled(tip, CornerRadius::ZERO, Color32::from_rgb(0xff, 0xd9, 0xa8));
}

/// What the painting at the top of the Benchmarks page shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scene {
    Idle,
    Ready,
    /// With the frame rate now and how much of the run is done, from 0 to 1.
    Running { fps: Option<f32>, done: Option<f32> },
}

/// The painting at the top of the Benchmarks page, with what comes next and the button that starts the queue. While
/// something runs, the frame rate and the progress are in its place.
/// The jaws are closed when the queue is ready and open while something runs. `blocked` says why the queue cannot
/// start. True when the button was clicked.
pub fn hero(ui: &mut Ui, p: &Palette, title: &str, detail: &str, scene: Scene, blocked: Option<&str>) -> bool {
    let height = if ui.ctx().screen_rect().height() < 760.0 { 132.0 } else { 150.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    let inner = rect.shrink(2.0);
    let texture = painting(ui.ctx(), "macabre_hero", match scene { Scene::Idle => "idle", Scene::Ready => "ready", Scene::Running { .. } => "running" });
    if scene == Scene::Idle {
        // The painting is three times as wide as it is high. The band with the skull and the hand is shown.
        let band = (3.0 * rect.height() / rect.width()).min(1.0);
        let top = (0.24 - band * 0.5).max(0.0);
        painter.image(texture.id(), inner, Rect::from_min_max(pos2(0.0, top), pos2(1.0, top + band)), Color32::WHITE);
    } else {
        // These fade to black at their left, where the words are.
        painter.rect_filled(inner, CornerRadius::ZERO, Color32::from_rgb(0x0b, 0x08, 0x07));
        let size = texture.size_vec2();
        let size = size * (inner.height() / size.y);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), Rect::from_min_size(inner.max - size, size), whole, Color32::WHITE.additive());
    }
    frame(&painter, rect, 34.0);

    let left = rect.left() + 26.0;
    painter.text(pos2(left, rect.top() + 16.0), Align2::LEFT_TOP, title, theme::title(p, 21.0), p.text);
    painter.text(pos2(left, rect.top() + 43.0), Align2::LEFT_TOP, detail, theme::regular(12.0), p.muted);
    if let Scene::Running { fps, done } = scene {
        let width = (rect.width() * 0.34).clamp(200.0, 330.0);
        progress(&painter, pos2(left - 6.0, rect.top() + 74.0), width, done);
        if let Some(done) = done {
            let words = format!("{:.0}% done", done.clamp(0.0, 1.0) * 100.0);
            painter.text(pos2(left, rect.top() + 104.0), Align2::LEFT_TOP, words, theme::regular(12.0), p.muted);
        }
        let size = height - 26.0;
        dial(&painter, p, pos2(left + width + 24.0 + size * 0.5, rect.center().y), size, fps);
        return false;
    }
    let size = vec2(RUN[2], RUN[3]) * 0.8;
    run_button(ui, Rect::from_min_size(pos2(left - 8.0, rect.top() + 70.0), size), blocked).clicked()
}

fn run_button(ui: &mut Ui, rect: Rect, blocked: Option<&str>) -> Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    if blocked.is_some() {
        child.disable();
    }
    let response = child.interact(rect.shrink2(vec2(6.0, 4.0)), Id::new("macabre_run"), Sense::click());
    draw(ui.painter(), nth(RUN, frame_of(&response)), rect, Color32::WHITE);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, blocked.is_none(), "Run benchmark"));
    match blocked {
        Some(why) => response.on_disabled_hover_text(why),
        None => response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Run the queue"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_lies_in_the_sheet_and_is_not_empty() {
        let sheet = picture(include_bytes!("../art/sprites.webp"));
        let single = [
            PROCESSOR, GRAPHICS, MEMORY, DRIVE, SCREEN, BOLT, GAUGE, GRAPH, GEAR, BARS, TEETH, BLINDFOLD, BIRD, CROWN, DIVIDER,
            SEAL, CORNER, RAIL_ACROSS, RAIL_DOWN, LOGO, DIAL, NEEDLE, PROGRESS, FILL, LINE_PLAY, LINE_STOP, LINE_PAUSE, LINE_UNDO,
            LINE_CROSS, LINE_TICK, LINE_PLUS, LINE_SAVE, LINE_EXPORT, LINE_IMPORT, LINE_FOLDER, LINE_COPY, LINE_REFRESH,
            LINE_SLIDERS, LINE_INFO,
        ];
        let strips = [
            (RUN, 5), (RED_BAR, 5), (BLACK_BAR, 5), (BADGE, 5), (PANEL, 4), (CHECK, 6), (RAVEN, RAVENS), (CANDLE, CANDLES),
        ];
        let strips = strips.into_iter().flat_map(|(place, count)| (0..count).map(move |frame| nth(place, frame)));
        for [left, top, width, height] in single.into_iter().chain(strips) {
            assert!(left + width <= sheet.width() as f32 && top + height <= sheet.height() as f32, "{left} {top}");
            let seen = (0..height as usize).flat_map(|y| (0..width as usize).map(move |x| (x, y)))
                .filter(|(x, y)| sheet[(left as usize + x, top as usize + y)].a() > 128).count();
            assert!(seen > 200, "{seen} pixels at {left} {top}");
        }
        let banner = picture(include_bytes!("../art/banner.webp"));
        assert_eq!(banner.width(), 3 * banner.height());
    }

    #[test]
    fn only_the_painting_that_is_seen_stays_in_the_memory() {
        let ctx = Context::default();
        let count = || ctx.tex_manager().read().num_allocated();
        let first = painting(&ctx, "page", "bird");
        let before = count();
        assert_eq!(painting(&ctx, "page", "bird").id(), first.id(), "it is read once");
        drop(first);
        for name in ["crown", "teeth", "key", "bird"] {
            let size = painting(&ctx, "page", name).size();
            assert!(size[0] >= 900 && size[1] >= 480, "{name}");
        }
        assert_eq!(count(), before);
        for name in ["ready", "running"] {
            let size = painting(&ctx, "hero", name).size();
            assert!(size[0] > 3 * size[1], "{name}");
        }
    }

    #[test]
    fn nothing_moves_while_something_runs() {
        let ctx = Context::default();
        let asked = |allowed: bool| {
            // The first frames ask for another one by themselves.
            let mut output = Default::default();
            for i in 0..4 {
                let input = egui::RawInput { time: Some(10.0 + i as f64), ..Default::default() };
                output = ctx.run(input, |ctx| {
                    allow_motion(ctx, allowed);
                    egui::CentralPanel::default().show(ctx, |ui| { candle(ui); live_sign(ui, !allowed); });
                });
            }
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        assert!(asked(false) > std::time::Duration::from_secs(60));
        assert!(asked(true) < std::time::Duration::from_secs(1));
    }

    #[test]
    fn the_needle_turns_from_one_end_of_the_dial_to_the_other() {
        let degrees = |fps: f32| needle_angle(fps).to_degrees().round();
        assert_eq!([0.0, 60.0, 120.0, 400.0, -5.0].map(degrees), [-130.0, 0.0, 130.0, 130.0, -130.0]);
    }

    #[test]
    fn a_click_on_the_words_ticks_the_box() {
        let ctx = Context::default();
        theme::setup_fonts(&ctx);
        let (mut on, mut place, mut changes) = (false, pos2(0.0, 0.0), 0);
        for pressed in [None, None, Some(true), Some(false), None] {
            let mut events = vec![egui::Event::PointerMoved(place)];
            if let Some(pressed) = pressed {
                let button = egui::PointerButton::Primary;
                events.push(egui::Event::PointerButton { pos: place, button, pressed, modifiers: Default::default() });
            }
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response = checkbox(ui, &mut on, RichText::new("Skip the warm-up flight"));
                    changes += usize::from(response.changed());
                    place = response.rect.right_center() - vec2(4.0, 0.0);
                });
            });
        }
        assert!(on && changes == 1);
    }

    #[test]
    fn the_run_button_only_starts_what_can_run() {
        let ctx = Context::default();
        theme::setup_fonts(&ctx);
        let p = Palette::from_snapshot(&serde_json::json!({
            "settings": {"theme": "m"}, "themes": [{"id": "m", "style": "macabre", "vars": {}}]
        }));
        assert!(p.macabre);
        let mut place = pos2(0.0, 0.0);
        let mut click = |blocked: Option<&str>| {
            let mut clicked = false;
            for pressed in [None, None, Some(true), Some(false)] {
                let mut events = vec![egui::Event::PointerMoved(place)];
                if let Some(pressed) = pressed {
                    let button = egui::PointerButton::Primary;
                    events.push(egui::Event::PointerButton { pos: place, button, pressed, modifiers: Default::default() });
                }
                let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0)));
                let _ = ctx.run(egui::RawInput { events, screen_rect, ..Default::default() }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let start = ui.cursor().min;
                        clicked |= hero(ui, &p, "Ready", "1 build", Scene::Ready, blocked);
                        place = start + vec2(100.0, 105.0);
                    });
                });
            }
            clicked
        };
        assert!(!click(Some("The queue is empty.")));
        assert!(click(None));
    }
}
