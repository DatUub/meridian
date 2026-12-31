//! Soft slate palette and egui styling for the native Meridian front end.
use eframe::egui::{
    self, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle,
    Visuals,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Shared colour roles used by every view.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub is_light: bool,
    /// Draws the artwork of the Crimson Macabre theme.
    pub macabre: bool,
    /// The fill of a primary button at rest, under the pointer and pressed, and its text, when the theme names them.
    pub cta: Option<([Color32; 3], Color32)>,
    pub canvas: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub card_inset: Color32,
    pub field: Color32,
    pub plot_bg: Color32,
    pub border: Color32,
    pub border_soft: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_fill: Color32,
    pub accent_line: Color32,
    pub green: Color32,
    pub amber: Color32,
    pub red: Color32,
    pub info: Color32,
    pub violet: Color32,
    pub frames_a: Color32,
    pub frames_b: Color32,
    pub frames_grid: Color32,
    pub frames_band: Color32,
}

/// A subdued status colour family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Green,
    Amber,
    Red,
    Info,
    #[allow(dead_code)]
    Violet,
}

impl Palette {
    pub fn soft_dark() -> Self {
        Self {
            is_light: false,
            macabre: false,
            cta: None,
            canvas: rgb(0x0f, 0x12, 0x17),
            sidebar: rgb(0x12, 0x16, 0x1d),
            card: rgb(0x17, 0x1c, 0x24),
            card_inset: rgb(0x1e, 0x24, 0x30),
            field: rgb(0x1e, 0x24, 0x30),
            plot_bg: rgb(0x13, 0x17, 0x1e),
            border: Color32::from_rgba_premultiplied(13, 13, 13, 13),
            border_soft: Color32::from_rgba_premultiplied(8, 8, 8, 8),
            text: rgb(0xe2, 0xe8, 0xf0),
            muted: rgb(0x94, 0xa3, 0xb8),
            dim: rgb(0x7f, 0x8c, 0x9e),
            accent: rgb(0x8d, 0xa9, 0xd9),
            accent_text: rgb(0xb9, 0xcc, 0xda),
            accent_fill: rgb(0x8d, 0xa9, 0xd9).gamma_multiply(0.17),
            accent_line: Color32::from_rgba_unmultiplied(0x7f, 0xa4, 0xbf, 98),
            green: rgb(0x80, 0xc6, 0xaa),
            amber: rgb(0xc9, 0xab, 0x78),
            red: rgb(0xe2, 0x9a, 0x9f),
            info: rgb(0x8f, 0xb2, 0xc8),
            violet: rgb(0xa9, 0x9d, 0xcb),
            frames_a: rgb(0x8f, 0xb0, 0xc7),
            frames_b: rgb(0xc2, 0xb0, 0xa4),
            frames_grid: Color32::from_rgba_unmultiplied(0xa0, 0xae, 0xc0, 42),
            frames_band: Color32::from_rgba_unmultiplied(0xa0, 0xae, 0xc0, 16),
        }
    }

    fn soft_light() -> Self {
        Self {
            is_light: true,
            macabre: false,
            cta: None,
            canvas: rgb(0xdf, 0xe3, 0xe8),
            sidebar: rgb(0xd8, 0xdd, 0xe3),
            card: rgb(0xee, 0xf1, 0xf4),
            card_inset: rgb(0xe7, 0xeb, 0xef),
            field: rgb(0xf8, 0xfa, 0xfb),
            plot_bg: rgb(0xeb, 0xef, 0xf3),
            border: rgb(0xba, 0xc3, 0xcf),
            border_soft: rgb(0xcf, 0xd6, 0xde),
            text: rgb(0x23, 0x2a, 0x33),
            muted: rgb(0x52, 0x60, 0x70),
            dim: rgb(0x67, 0x75, 0x86),
            accent: rgb(0x4f, 0x70, 0x8d),
            accent_text: rgb(0x36, 0x56, 0x70),
            accent_fill: Color32::from_rgba_unmultiplied(0x4f, 0x70, 0x8d, 34),
            accent_line: Color32::from_rgba_unmultiplied(0x4f, 0x70, 0x8d, 92),
            green: rgb(0x4d, 0x79, 0x60),
            amber: rgb(0x84, 0x68, 0x39),
            red: rgb(0x95, 0x55, 0x55),
            info: rgb(0x4b, 0x6f, 0x84),
            violet: rgb(0x67, 0x5b, 0x8c),
            frames_a: rgb(0x5f, 0x7f, 0x9b),
            frames_b: rgb(0x97, 0x76, 0x6f),
            frames_grid: Color32::from_rgba_unmultiplied(0x5f, 0x78, 0x96, 38),
            frames_band: Color32::from_rgba_unmultiplied(0x5f, 0x78, 0x96, 16),
        }
    }

    /// Reads the active theme from the shared state. Built-in defaults match the softened slate look.
    pub fn from_snapshot(snapshot: &Value) -> Self {
        let settings = &snapshot["settings"];
        let theme_id = settings["theme"].as_str().unwrap_or("nova-blue");
        let themes = snapshot["themes"].as_array();
        let theme = themes.and_then(|list| {
            list.iter().find(|t| t["id"].as_str() == Some(theme_id))
        });

        let mut palette = match theme {
            Some(theme) if theme["mode"].as_str() == Some("light") => Self::soft_light(),
            _ => Self::soft_dark(),
        };
        let light_mode = theme
            .and_then(|t| t["vars"]["--bg-base"].as_str())
            .and_then(parse_css_color)
            .map(|c| c.r() as u32 + c.g() as u32 + c.b() as u32 > 480)
            .unwrap_or(false);
        if light_mode && !palette.is_light {
            palette = Self::soft_light();
        }

        let Some(theme) = theme else { return palette; };
        palette.macabre = theme["style"].as_str() == Some("macabre");
        let vars = &theme["vars"];
        let color = |name: &str| vars[name].as_str().and_then(parse_css_color);
        if let Some(c) = color("--bg-base") { palette.canvas = c; }
        if let Some(c) = color("--bg-panel") { palette.card = over(c, palette.canvas); }
        if let Some(c) = color("--bg-sidebar") { palette.sidebar = over(c, palette.canvas); }
        if let Some(c) = color("--border-subtle") { palette.border = over(c, palette.card); }
        if let Some(c) = color("--text") { palette.text = over(c, palette.card); }
        if let Some(c) = color("--muted") { palette.muted = over(c, palette.card); }
        if let Some(c) = color("--dim") { palette.dim = over(c, palette.card); }
        if let Some(c) = color("--accent") { palette.accent = over(c, palette.card); }
        if let Some(c) = color("--accent-bright") { palette.accent_text = over(c, palette.card); }
        if let Some(c) = color("--green") { palette.green = over(c, palette.card); }
        if let Some(c) = color("--amber") { palette.amber = over(c, palette.card); }
        if let Some(c) = color("--red") { palette.red = over(c, palette.card); }
        if let Some(c) = color("--info") { palette.info = over(c, palette.card); }
        if let Some(c) = color("--violet") { palette.violet = over(c, palette.card); }
        if let Some(c) = color("--frames-a") { palette.frames_a = over(c, palette.plot_bg); }
        if let Some(c) = color("--frames-b") { palette.frames_b = over(c, palette.plot_bg); }
        if let Some(c) = color("--frames-grid") { palette.frames_grid = over(c, palette.plot_bg); }
        if let Some(c) = color("--frames-band") { palette.frames_band = over(c, palette.plot_bg); }

        let accent_fill = vars["--accent-soft"].as_str().and_then(parse_css_color);
        if let Some(c) = accent_fill {
            palette.accent_fill = if c.a() > 0 { c } else { with_alpha(palette.accent, 38) };
        } else {
            palette.accent_fill = with_alpha(palette.accent, if palette.is_light { 32 } else { 40 });
        }
        palette.accent_line = with_alpha(palette.accent, if palette.is_light { 96 } else { 100 });
        if palette.accent_text == Self::soft_dark().accent_text {
            palette.accent_text = mix(palette.accent, palette.text, 0.55);
        }

        if palette.is_light {
            palette.card_inset = mix(palette.card, palette.canvas, 0.40);
            palette.field = mix(palette.card, palette.canvas, 0.30);
            palette.plot_bg = mix(palette.card, palette.canvas, 0.35);
            palette.border_soft = mix(palette.card, palette.border, 0.42);
            palette.frames_grid = Color32::from_rgba_unmultiplied(0x44, 0x5d, 0x78, 38);
            palette.frames_band = Color32::from_rgba_unmultiplied(0x44, 0x5d, 0x78, 15);
        } else {
            palette.card_inset = mix(palette.card, palette.accent, 0.08);
            palette.field = palette.card_inset;
            palette.plot_bg = mix(palette.canvas, palette.card, 0.50);
            palette.border_soft = mix(palette.card, palette.border, 0.55);
        }
        if let Some(c) = color("--bg-field") { palette.field = over(c, palette.card); }
        let cta = ["--cta-solid", "--cta-hover", "--cta-pressed", "--cta-text"].map(|name| color(name).map(|c| over(c, palette.card)));
        if let [Some(rest), Some(hover), Some(pressed), Some(text)] = cta {
            palette.cta = Some(([rest, hover, pressed], text));
        }
        palette
    }

    pub fn tone(&self, tone: Tone) -> (Color32, Color32, Color32) {
        let base = match tone {
            Tone::Neutral => self.muted,
            Tone::Accent => self.accent,
            Tone::Green => self.green,
            Tone::Amber => self.amber,
            Tone::Red => self.red,
            Tone::Info => self.info,
            Tone::Violet => self.violet,
        };
        let fill = with_alpha(base, if self.is_light { 28 } else { 32 });
        let line = with_alpha(base, if self.is_light { 82 } else { 74 });
        let text = if self.is_light { mix(base, self.text, 0.18) } else { mix(base, self.text, 0.30) };
        (fill, line, text)
    }
}

pub fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// Mixes two colours: `t = 0` returns `a`, `t = 1` returns `b`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()), lerp(a.a(), b.a()))
}

/// The solid colour that `color` has when it lies on `base`.
pub fn over(color: Color32, base: Color32) -> Color32 {
    if color.a() == 255 {
        return Color32::from_rgb(color.r(), color.g(), color.b());
    }
    let alpha = color.a() as f32 / 255.0;
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    mix(base, Color32::from_rgb(r, g, b), alpha)
}

pub fn parse_css_color(raw: &str) -> Option<Color32> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let hex = hex.trim();
        if !hex.is_ascii() { return None; }
        let parse = |part: &str| u8::from_str_radix(part, 16).ok();
        return match hex.len() {
            3 => Some(rgb(
                parse(&hex[0..1].repeat(2))?,
                parse(&hex[1..2].repeat(2))?,
                parse(&hex[2..3].repeat(2))?,
            )),
            4 => Some(Color32::from_rgba_unmultiplied(
                parse(&hex[0..1].repeat(2))?,
                parse(&hex[1..2].repeat(2))?,
                parse(&hex[2..3].repeat(2))?,
                parse(&hex[3..4].repeat(2))?,
            )),
            6 => Some(rgb(parse(&hex[0..2])?, parse(&hex[2..4])?, parse(&hex[4..6])?)),
            8 => Some(Color32::from_rgba_unmultiplied(
                parse(&hex[0..2])?,
                parse(&hex[2..4])?,
                parse(&hex[4..6])?,
                parse(&hex[6..8])?,
            )),
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    let body = lower.strip_prefix("rgba(").or_else(|| lower.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<&str> = body.split(',').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    let channel = |part: &str| -> Option<u8> {
        if let Some(pct) = part.strip_suffix('%') {
            return pct.trim().parse::<f32>().ok().map(|v| (v * 2.55).round().clamp(0.0, 255.0) as u8);
        }
        part.parse::<f32>().ok().map(|v| v.round().clamp(0.0, 255.0) as u8)
    };
    let r = channel(parts[0])?;
    let g = channel(parts[1])?;
    let b = channel(parts[2])?;
    let a = if parts.len() >= 4 {
        let part = parts[3];
        if let Some(pct) = part.strip_suffix('%') {
            pct.trim().parse::<f32>().ok().map(|v| (v * 2.55).round().clamp(0.0, 255.0) as u8)
        } else {
            part.parse::<f32>().ok().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
        }
    } else {
        Some(255)
    };
    Some(Color32::from_rgba_unmultiplied(r, g, b, a.unwrap_or(255)))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Inter SemiBold".into()))
}

/// The font of titles: a serif face in the Macabre style, and a lighter one where it is large.
pub fn title(p: &Palette, size: f32) -> FontId {
    let face = if size < 18.0 { "Title Serif" } else { "Display Serif" };
    if p.macabre { FontId::new(size, FontFamily::Name(face.into())) } else { semibold(size) }
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Inter Regular".into()))
}

pub fn setup_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let faces: [(_, _, &'static [u8]); 4] = [
        (regular(13.0).family, "Inter Regular", include_bytes!("../fonts/Inter-Regular.ttf")),
        (semibold(13.0).family, "Inter SemiBold", include_bytes!("../fonts/Inter-SemiBold.ttf")),
        (FontFamily::Proportional, "Inter Medium", include_bytes!("../fonts/Inter-Medium.ttf")),
        (FontFamily::Monospace, "JetBrains Mono", include_bytes!("../fonts/JetBrainsMono-Regular.ttf")),
    ];
    for (family, name, bytes) in faces {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let fallback = fonts.families[&FontFamily::Proportional].clone();
        fonts.families.entry(family).or_insert(fallback).insert(0, name.into());
    }
    // A serif face of the PC, so none has to come with the app. Without one the titles stay as in the other themes.
    let windows = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default());
    for (name, of_windows, of_linux) in [("Title Serif", "georgiab.ttf", "DejaVuSerif-Bold.ttf"), ("Display Serif", "georgia.ttf", "DejaVuSerif.ttf")] {
        let faces = [windows.join("Fonts").join(of_windows), std::path::Path::new("/usr/share/fonts/truetype/dejavu").join(of_linux)];
        let mut serif = fonts.families[&semibold(13.0).family].clone();
        if let Some(bytes) = faces.iter().find_map(|face| std::fs::read(face).ok()) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            serif.insert(0, name.into());
        }
        fonts.families.insert(FontFamily::Name(name.into()), serif);
    }
    ctx.set_fonts(fonts);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionState {
    Rest,
    Hover,
    Pressed,
    Disabled,
}

impl ActionState {
    pub fn of(response: &egui::Response) -> Self {
        if !response.enabled() {
            Self::Disabled
        } else if response.is_pointer_button_down_on() {
            Self::Pressed
        } else if response.hovered() || response.has_focus() {
            Self::Hover
        } else {
            Self::Rest
        }
    }
}

pub struct ActionColors {
    pub fill: Color32,
    pub border: Color32,
    pub text: Color32,
}

impl Palette {
    /// Blend opaque theme colors so controls keep their edges on cards and insets alike.
    pub fn action(&self, kind: ButtonKind, state: ActionState) -> ActionColors {
        let step = match state {
            ActionState::Disabled => return ActionColors {
                fill: mix(self.card, self.text, 0.035),
                border: mix(self.card, self.text, 0.10),
                text: mix(self.card, self.muted, 0.69),
            },
            ActionState::Rest => 0,
            ActionState::Hover => 1,
            ActionState::Pressed => 2,
        };
        let (tint, strengths, text) = match kind {
            ButtonKind::Primary => (self.accent, [0.43, 0.54, 0.34], self.text),
            ButtonKind::Secondary => (self.text, [0.105, 0.16, 0.075], self.text),
            ButtonKind::Ghost => (self.text, [0.075, 0.13, 0.05], self.text),
            ButtonKind::Danger => (self.red, [0.18, 0.26, 0.13], mix(self.red, self.text, 0.45)),
        };
        if let (ButtonKind::Primary, Some((fills, text))) = (kind, self.cta) {
            return ActionColors { fill: fills[step], border: mix(fills[step], self.accent, [0.40, 0.62, 0.80][step]), text };
        }
        if self.macabre && matches!(kind, ButtonKind::Secondary | ButtonKind::Ghost) {
            // Only a thin edge, and none for a link.
            let fill = mix(self.card, self.text, [0.0, 0.07, 0.03][step]);
            let ghost = kind == ButtonKind::Ghost;
            return ActionColors {
                fill,
                border: if ghost { fill } else { mix(self.card, self.accent, [0.32, 0.6, 0.8][step]) },
                text: if ghost { self.accent_text } else { self.text },
            };
        }
        let fill = mix(self.card, tint, strengths[step]);
        let edge = if kind == ButtonKind::Danger { self.red } else { self.accent };
        ActionColors {
            fill,
            border: mix(fill, edge, [0.30, 0.56, 0.76][step]),
            text,
        }
    }
}

/// Applies the palette and a calm, compact text hierarchy to egui.
pub fn apply_style(ctx: &Context, p: &Palette) {
    ctx.set_theme(if p.is_light { egui::Theme::Light } else { egui::Theme::Dark });
    let mut visuals: Visuals = if p.is_light { Visuals::light() } else { Visuals::dark() };
    visuals.dark_mode = !p.is_light;
    visuals.override_text_color = Some(p.text);
    visuals.panel_fill = p.canvas;
    visuals.window_fill = p.card;
    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.menu_corner_radius = egui::CornerRadius::same(6);
    visuals.extreme_bg_color = p.field;
    visuals.faint_bg_color = p.card;
    visuals.code_bg_color = p.field;
    visuals.hyperlink_color = p.accent_text;
    visuals.warn_fg_color = p.amber;
    visuals.error_fg_color = p.red;
    visuals.selection.bg_fill = p.accent_fill;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent_line);
    visuals.widgets.noninteractive.bg_fill = p.card;
    visuals.widgets.noninteractive.weak_bg_fill = p.card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(6);
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    let widgets = &mut visuals.widgets;
    for (widget, state) in [
        (&mut widgets.inactive, ActionState::Rest),
        (&mut widgets.hovered, ActionState::Hover),
        (&mut widgets.active, ActionState::Pressed),
        (&mut widgets.open, ActionState::Pressed),
    ] {
        let mut colors = p.action(ButtonKind::Secondary, state);
        if p.macabre {
            // Lists and sliders lie a little lower than the buttons.
            colors.fill = mix(p.field, colors.fill, [0.0, 0.5, 0.25, 0.0][state as usize]);
        }
        widget.bg_fill = colors.fill;
        widget.weak_bg_fill = colors.fill;
        widget.bg_stroke = Stroke::new(1.0_f32, colors.border);
        widget.fg_stroke = Stroke::new(1.0_f32, colors.text);
        widget.corner_radius = egui::CornerRadius::same(if p.macabre { 4 } else { 6 });
        widget.expansion = 0.0;
    }
    // The rail of a slider, which would vanish on a card.
    if p.macabre { visuals.widgets.inactive.bg_fill = p.border; }
    ctx.set_visuals(visuals.clone());

    let mut text_styles: BTreeMap<TextStyle, FontId> = BTreeMap::new();
    text_styles.insert(TextStyle::Heading, semibold(22.0));
    text_styles.insert(TextStyle::Body, FontId::new(13.0, FontFamily::Proportional));
    text_styles.insert(TextStyle::Button, FontId::new(13.0, FontFamily::Proportional));
    text_styles.insert(TextStyle::Small, regular(11.5));
    text_styles.insert(TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace));
    let macabre = p.macabre;
    ctx.all_styles_mut(move |style| {
        style.text_styles = text_styles.clone();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size = egui::vec2(32.0, 30.0);
        style.spacing.combo_width = 180.0;
        style.spacing.window_margin = Margin::same(14);
        style.spacing.menu_margin = Margin::same(8);
        // In the colour of a button, not of the text: a bar of bone beside the brass is too loud.
        style.spacing.scroll.foreground_color = !macabre;
        style.visuals = visuals.clone();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_states_are_distinct_on_both_surfaces() {
        use ActionState::*;
        use ButtonKind::*;
        for p in [Palette::soft_dark(), Palette::soft_light()] {
            for kind in [Primary, Secondary, Ghost, Danger] {
                let states = [Rest, Hover, Pressed, Disabled].map(|state| p.action(kind, state));
                for (i, colors) in states.iter().enumerate() {
                    assert_ne!(colors.fill, p.card);
                    assert_ne!(colors.fill, p.card_inset);
                    assert_ne!(colors.fill, colors.border);
                    assert!(states[..i].iter().all(|other| other.fill != colors.fill));
                }
            }
        }
    }
}

#[test]
fn dark_theme_keeps_custom_surfaces() {
    let palette = Palette::from_snapshot(&serde_json::json!({
        "settings":{"theme":"custom"},
        "themes":[{"id":"custom","vars":{"--bg-base":"#151125","--bg-sidebar":"#211433","--bg-panel":"#221734"}}]
    }));
    assert_eq!(palette.canvas, rgb(21,17,37));
    assert_eq!(palette.sidebar, rgb(33,20,51));
    assert_eq!(palette.card, rgb(34,23,52));
}
