//! The artwork of the Crimson Macabre theme. A theme file with `"style": "macabre"` turns it on; the seal is the app's
//! own mark and shows in every theme.
use crate::theme::{self, Palette};
use crate::widgets::NavIcon;
use eframe::egui::{
    self, pos2, vec2, Color32, ColorImage, Context, Id, Mesh, Painter, Rect, RichText, Sense, Shape, TextureHandle, TextureOptions, Ui,
};

/// Where a picture is in the sheet: left, top, width and height in its pixels.
type Place = [f32; 4];

const TEETH: Place = [2.0, 2.0, 256.0, 256.0];
const BLINDFOLD: Place = [262.0, 2.0, 256.0, 256.0];
const BIRD: Place = [522.0, 2.0, 256.0, 256.0];
const CROWN: Place = [782.0, 2.0, 256.0, 256.0];
const LOGO: Place = [1042.0, 2.0, 400.0, 210.0];
const SEAL: Place = [1446.0, 2.0, 146.0, 161.0];

fn picture(bytes: &[u8]) -> ColorImage {
    let pixels = image::load_from_memory(bytes).expect("a picture of the app").to_rgba8();
    ColorImage::from_rgba_unmultiplied([pixels.width() as usize, pixels.height() as usize], &pixels)
}

/// The picture with this name. Of the large ones only the one that is seen is in the memory: `slot` holds the last one
/// that was drawn there.
fn painting(ctx: &Context, slot: &'static str, name: &'static str) -> TextureHandle {
    let id = Id::new(slot);
    if let Some((now, texture)) = ctx.data(|data| data.get_temp::<(&'static str, TextureHandle)>(id)) {
        if now == name { return texture; }
    }
    let bytes: &[u8] = match name {
        "sheet" => include_bytes!("../art/sprites.webp"),
        "bird" => include_bytes!("../art/page-bird.webp"),
        "crown" => include_bytes!("../art/page-crown.webp"),
        "teeth" => include_bytes!("../art/page-teeth.webp"),
        _ => include_bytes!("../art/page-key.webp"),
    };
    // Most pictures are drawn at a third of their size.
    let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
    let texture = ctx.load_texture(name, picture(bytes), options);
    ctx.data_mut(|data| data.insert_temp(id, (name, texture.clone())));
    texture
}

/// Draws a picture of the sheet as large as it fits into `rect`, in its middle.
fn draw(painter: &Painter, place: Place, rect: Rect) {
    let sheet = painting(painter.ctx(), "macabre_sheet", "sheet");
    let [left, top, width, height] = place;
    let size = vec2(width, height) * (rect.size() / vec2(width, height)).min_elem();
    let whole = sheet.size_vec2();
    let uv = Rect::from_min_size((vec2(left, top) / whole).to_pos2(), vec2(width, height) / whole);
    painter.image(sheet.id(), Rect::from_center_size(rect.center(), size), uv, Color32::WHITE);
}

/// Draws a painting with its lower right corner at the one of `rect`. Its dark parts are black: added to the colour
/// below, they vanish.
fn paint(painter: &Painter, slot: &'static str, name: &'static str, rect: Rect, room: egui::Vec2, light: u8) {
    let texture = painting(painter.ctx(), slot, name);
    let size = texture.size_vec2();
    let size = size * (room / size).min_elem();
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(texture.id(), Rect::from_min_size(rect.max - size, size), whole, Color32::from_gray(light).additive());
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
    paint(painter, "macabre_page", name, rect, rect.size() * vec2(0.95, high), 150);
}

/// The painting at the right of the start screen. It fades into the page at its lower edge.
pub fn start(painter: &Painter, p: &Palette, rect: Rect) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    paint(&painter, "macabre_page", "key", rect, rect.size() * vec2(0.5, 1.0), 255);
    let fade = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 90.0), rect.max);
    let mut mesh = Mesh::default();
    for (at, color) in [
        (fade.left_top(), Color32::TRANSPARENT), (fade.right_top(), Color32::TRANSPARENT),
        (fade.left_bottom(), p.canvas), (fade.right_bottom(), p.canvas),
    ] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// The round picture above the words of a list without entries.
pub fn emblem(ui: &mut Ui, title: &str) {
    let place = if title.starts_with("Nothing matches") || title.starts_with("No completed") { BLINDFOLD }
        else if title.contains("flights yet") { BIRD }
        else if title.contains("runs yet") { CROWN }
        else { TEETH };
    let (rect, _) = ui.allocate_exact_size(vec2(112.0, 112.0), Sense::hover());
    draw(ui.painter(), place, rect);
}

/// The mark and the name of the app at the top of the sidebar. `room` is the height that the mark may take.
pub fn wordmark(ui: &mut Ui, p: &Palette, room: f32) {
    let place = if p.macabre { LOGO } else { SEAL };
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let height = room.min(if p.macabre { 74.0 } else { 56.0 });
        if height >= 30.0 {
            let (rect, _) = ui.allocate_exact_size(vec2(height * place[2] / place[3], height), Sense::hover());
            draw(ui.painter(), place, rect);
        }
        let name = RichText::new("Macabre").font(theme::title(p, 22.0)).color(p.accent_text);
        ui.add(egui::Label::new(name).selectable(false)).on_hover_text("Macabre Bench Tool");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_lies_in_the_sheet_and_is_not_empty() {
        let sheet = picture(include_bytes!("../art/sprites.webp"));
        for [left, top, width, height] in [TEETH, BLINDFOLD, BIRD, CROWN, LOGO, SEAL] {
            assert!(left + width <= sheet.width() as f32 && top + height <= sheet.height() as f32, "{left} {top}");
            let seen = (0..height as usize).flat_map(|y| (0..width as usize).map(move |x| (x, y)))
                .filter(|(x, y)| sheet[(left as usize + x, top as usize + y)].a() > 128).count();
            assert!(seen > 200, "{seen} pixels at {left} {top}");
        }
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
    }
}
