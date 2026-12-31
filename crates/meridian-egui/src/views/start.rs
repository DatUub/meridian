//! The start screen: which build, which test, which console, and one button. While something runs, how far it is.
//! Below it the last flight.
use crate::app::{MeridianApp, ResultsTab, View};
use crate::data::{active_kit, arr, bool_at, build_has_exe, first_text, flight_id, flight_name, fps_text, num, obj, pretty_name, s, short_date, shown_track};
use crate::frames::fps_by_second;
use crate::theme::{self, ActionState, Palette, Tone};
use crate::widgets::{self, ButtonKind};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, Id, Label, Layout, Rect, RichText, Sense, Shape, Stroke, Ui, UiBuilder,
};
use meridian_lib::egui_bridge as bridge;
use serde_json::Value;

/// The free space at the right edge. The page has none there, for the painting.
pub(super) const EDGE: f32 = 28.0;
const FREECAM: &str = "Freecam (Default)";

/// What was chosen in one of the lists.
enum Choice {
    Build(String),
    Kit(String),
    Route(String),
    Console(&'static str),
    Open(View),
}

impl MeridianApp {
    /// True when a run was started.
    pub(super) fn start_screen(&mut self, ui: &mut Ui) -> bool {
        let p = self.palette.clone();
        let running = bool_at(obj(&self.snapshot, "live"), "running");
        let tall = ui.clip_rect().height() >= 760.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), if tall { 500.0 } else { 470.0 }), Sense::hover());
        if p.macabre && s(obj(&self.snapshot, "settings"), "background_image").is_empty() {
            let edge = Rect::from_min_max(pos2(rect.left() - EDGE, rect.top()), rect.max);
            crate::macabre::start(ui.painter(), &p, edge);
        }
        let column = Rect::from_min_size(rect.min, vec2((rect.width() * 0.6).clamp(400.0, 640.0), rect.height()));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)));
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(if tall { 44.0 } else { 24.0 });
        if running {
            self.running_now(&mut ui, &p);
            return false;
        }
        self.choices(&mut ui, &p)
    }

    fn choices(&mut self, ui: &mut Ui, p: &Palette) -> bool {
        let size = if ui.available_width() >= 540.0 { 46.0 } else { 36.0 };
        ui.add(Label::new(RichText::new("How fast is this build?").font(theme::title(p, size)).color(p.text)).selectable(false));
        ui.add_space(22.0);

        let mut choice = None;
        let builds = arr(&self.snapshot, "builds");
        let history = arr(obj(&self.snapshot, "freecam"), "history");
        let build = self.selected_build.as_deref().and_then(|slug| builds.iter().find(|card| s(card, "slug") == slug));
        let (value, note) = match build {
            Some(card) => (build_name(card), build_note(card, history)),
            None => ("No build yet".to_string(), "Add one on the Builds page.".to_string()),
        };
        choice_row(ui, p, "Build", &value, &note, |ui| {
            for card in builds.iter().filter(|card| !bool_at(card, "blocked")) {
                let slug = s(card, "slug");
                if option(ui, p, self.selected_build.as_deref() == Some(slug), &build_name(card)) {
                    choice = Some(Choice::Build(slug.to_string()));
                }
            }
            if option(ui, p, false, "Add or change builds...") {
                choice = Some(Choice::Open(View::Builds));
            }
        });

        let kit = active_kit(&self.snapshot);
        let freecam = kit.key == "freecam";
        let freecam_state = obj(&self.snapshot, "freecam");
        let routes = arr(freecam_state, "routes");
        let route = routes.iter().find(|route| s(route, "file") == s(freecam_state, "route")).filter(|_| freecam);
        let (value, note) = match route {
            Some(route) => (route_name(route), "A warm-up, then one measured flight".to_string()),
            None if freecam => ("Freecam".to_string(), "No track or route is chosen".to_string()),
            None => (kit.name.clone(), "Plays from saves. Watch the first run of a build.".to_string()),
        };
        choice_row(ui, p, "Test", &value, &note, |ui| {
            for entry in routes {
                if option(ui, p, route.is_some_and(|route| s(route, "file") == s(entry, "file")), &route_name(entry)) {
                    choice = Some(Choice::Route(s(entry, "file").to_string()));
                }
            }
            for label in arr(obj(&self.snapshot, "project"), "testKitOptions").iter().filter_map(Value::as_str).filter(|label| *label != FREECAM) {
                if option(ui, p, !freecam && kit.label == label, label) {
                    choice = Some(Choice::Kit(label.to_string()));
                }
            }
            if option(ui, p, false, "Record or import a route...") {
                choice = Some(Choice::Open(View::Kit));
            }
        });

        let console = s(obj(&self.snapshot, "project"), "benchmarkConsole");
        let consoles = [("", if freecam { "Series S" } else { "As the kit says" }), ("series-s", "Series S"), ("series-x", "Series X")];
        let value = consoles.iter().find(|(id, _)| *id == console).map_or(console, |(_, label)| label);
        let memory = num(obj(&self.snapshot, "pcSpec"), "GPU Memory (MB)").unwrap_or(0.0) / 1024.0;
        choice_row(ui, p, "Console", value, console_note(console, freecam, memory), |ui| {
            // For a flight the first one is Series S too.
            for (id, label) in consoles.into_iter().skip(usize::from(freecam)) {
                if option(ui, p, id == console || freecam && console.is_empty() && id == "series-s", label) {
                    choice = Some(Choice::Console(id));
                }
            }
        });
        let line = ui.cursor().left_top();
        ui.painter().hline(line.x..=line.x + ui.available_width(), line.y, Stroke::new(1.0_f32, p.border_soft));
        ui.add_space(24.0);

        let blocked = blocked(&self.snapshot, build);
        let seconds = route.and_then(|route| num(route, "seconds")).filter(|seconds| *seconds > 0.0);
        let clicked = ui.horizontal(|ui| {
            let clicked = start_button(ui, p, blocked.is_none());
            ui.add_space(14.0);
            let (words, color) = match &blocked {
                Some(why) => (why.clone(), p.amber),
                None => (length_words(seconds), p.muted),
            };
            ui.add(Label::new(RichText::new(words).size(13.0).color(color)).wrap().selectable(false));
            clicked
        }).inner;

        if let Some(choice) = choice {
            self.choose(choice);
        }
        if !clicked { return false; }
        let Some(slug) = self.selected_build.clone() else { return false; };
        match self.start_test(ui.ctx(), &slug) {
            Ok(()) => self.set_notice("The test starts. Leave the PC alone until it ends.", Tone::Info),
            Err(why) => {
                self.set_notice(why, Tone::Red);
                return false;
            }
        }
        true
    }

    fn choose(&mut self, choice: Choice) {
        let answer = match choice {
            Choice::Build(slug) => {
                self.selected_build = Some(slug);
                return;
            }
            Choice::Open(view) => return self.navigate(view),
            Choice::Kit(label) => bridge::set_active_kit(&label),
            Choice::Route(file) => bridge::flights::set_route(&file).and_then(|_| {
                if self.active_kit_key() == "freecam" { Ok(bridge::snapshot()) } else { bridge::set_active_kit(FREECAM) }
            }),
            Choice::Console(id) => bridge::set_benchmark_console(id),
        };
        match answer {
            Ok(snapshot) => {
                self.snapshot = snapshot;
                self.freecam_ui.reload();
                self.sync_defaults();
            }
            Err(why) => self.set_notice(why, Tone::Red),
        }
    }

    /// Runs this one build with the chosen kit. Other rows of the queue stay as they are.
    fn start_test(&mut self, ctx: &egui::Context, slug: &str) -> Result<(), String> {
        let freecam = self.active_kit_key() == "freecam";
        let row = |app: &Self| queue_row(arr(&app.snapshot, "queue"), slug, freecam);
        if row(self).is_none() {
            let (snapshot, _) = bridge::builds::builds_enqueue(slug)?;
            super::builds::install_snapshot(self, ctx, snapshot);
        }
        let (id, paused) = row(self).ok_or("The build could not be put in the queue.")?;
        if paused {
            self.snapshot = bridge::queue_action("resume", std::slice::from_ref(&id))?;
        }
        bridge::flights::start_queue(&[id])
    }

    fn running_now(&mut self, ui: &mut Ui, p: &Palette) {
        let live = obj(&self.snapshot, "live");
        let label = s(live, "label");
        let (state, scene, summary) = super::bench::live_summary(live);
        ui.add(Label::new(RichText::new(if label.is_empty() { "Getting ready" } else { label }).font(theme::title(p, 38.0)).color(p.text)).truncate().selectable(false));
        ui.add_space(8.0);
        ui.add(Label::new(RichText::new(format!("{} · {scene}", pretty_name(state))).size(14.0).color(p.muted)).truncate().selectable(false));
        ui.add_space(34.0);
        let fps = live_number(live, "fps").map_or_else(|| "-".to_string(), |fps| format!("{fps:.0}"));
        ui.horizontal(|ui| {
            ui.add(Label::new(RichText::new(fps).font(theme::semibold(84.0)).color(p.text)).selectable(false));
            ui.add(Label::new(RichText::new("fps now").size(14.0).color(p.muted)).selectable(false));
        });
        ui.add_space(22.0);
        let done = live_number(live, "progress").map(|done| done.clamp(0.0, 1.0));
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        ui.painter().rect_filled(bar, CornerRadius::same(3), p.border);
        if let Some(done) = done {
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * done, 6.0)), CornerRadius::same(3), p.frames_a);
        }
        ui.add_space(10.0);
        let summary = done.map_or(summary.clone(), |done| format!("{:.0}% done   {summary}", done * 100.0));
        ui.add(Label::new(RichText::new(summary).size(12.5).color(p.muted)).wrap().selectable(false));
        ui.add_space(26.0);
        if widgets::button(ui, p, "Stop the test", ButtonKind::Danger, true).clicked() {
            match self.bench_ui.abort() {
                Ok(()) => self.set_notice("Abort requested.", Tone::Info),
                Err(why) => self.set_notice(why, Tone::Red),
            }
        }
    }

    /// The last flight with numbers: its frame rate over the time, and each scene.
    pub(super) fn last_result(&mut self, ui: &mut Ui) {
        let p = self.palette.clone();
        let history = arr(obj(&self.snapshot, "freecam"), "history");
        let Some(flight) = history.iter().find(|flight| num(obj(flight, "measured"), "fps").is_some()) else { return; };
        let measured = obj(flight, "measured");
        let (fps, low) = (num(measured, "fps"), num(measured, "low_1pct_fps"));
        let about = [flight_name(flight), first_text(flight, &["console_label", "console"]), short_date(&first_text(flight, &["started_utc", "finished_utc"]))];
        let about = about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
        let series = self.last_flight.of_with(Some(s(flight, "dir")), ui.ctx(), |dir| fps_by_second(&bridge::flight_frames(dir)));
        let id = flight_id(flight);
        let (mut open, mut compare) = (false, false);
        let gap = 36.0;
        let left = (ui.available_width() - gap) * 0.58;
        let right = ui.available_width() - gap - left;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(vec2(left, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left);
                ui.horizontal(|ui| {
                    widgets::heading(ui, &p, "Last result", 18.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(Label::new(RichText::new(about).size(12.5).color(p.muted)).truncate().selectable(false));
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 34.0;
                    let of_60 = fps.map_or_else(|| "-".to_string(), |fps| format!("{:.0}%", fps / 60.0 * 100.0));
                    for (value, words, size) in [(fps_text(fps), "average fps", 52.0), (fps_text(low), "1% low", 28.0), (of_60, "of 60 fps", 28.0)] {
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            // All three stand on the same line.
                            ui.add_space((52.0 - size) * 1.2);
                            ui.add(Label::new(RichText::new(value).font(theme::semibold(size)).color(p.text)).selectable(false));
                            widgets::muted(ui, &p, words, 12.5);
                        });
                    }
                });
                ui.add_space(10.0);
                fps_graph(ui, &p, series);
            });
            ui.add_space(gap);
            ui.allocate_ui_with_layout(vec2(right, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(right);
                ui.spacing_mut().item_spacing.y = 0.0;
                scene_row(ui, &p, ["Scene", "Avg fps", "1% low"], None);
                for pass in arr(measured, "passes") {
                    let low = num(pass, "low_1pct_fps");
                    scene_row(ui, &p, [&scene_name(s(pass, "name")), &fps_text(num(pass, "fps")), &fps_text(low)], Some(low.is_some_and(|low| low < 10.0)));
                }
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    open = widgets::button(ui, &p, "Open full result", ButtonKind::Secondary, true).clicked();
                    compare = widgets::button(ui, &p, "Compare with another", ButtonKind::Secondary, true).clicked();
                });
            });
        });
        ui.add_space(20.0);
        if open || compare {
            self.navigate(View::Results);
            self.results.tab = ResultsTab::Freecam;
            if open { self.results.open_flight = Some(id); } else { self.results.compare_a = Some(id); }
        }
    }
}

fn build_name(card: &Value) -> String {
    first_text(card, &["name", "slug"])
}

fn build_note(card: &Value, history: &[Value]) -> String {
    if !build_has_exe(card) {
        return "Not built yet. It is built first.".to_string();
    }
    let last = history.iter().filter(|flight| s(flight, "slug") == s(card, "slug") && !flight["imported"].is_object())
        .find_map(|flight| Some((num(obj(flight, "measured"), "fps")?, first_text(flight, &["console_label", "console"]))));
    match last {
        Some((fps, console)) => format!("Last result: {fps:.1} fps on {console}"),
        None => "No result yet".to_string(),
    }
}

fn route_name(route: &Value) -> String {
    let name = pretty_name(&shown_track(s(route, "name")));
    match num(route, "zones") {
        Some(zones) if bool_at(route, "track") => format!("{name}, {zones:.0} scenes"),
        _ => name,
    }
}

/// The scenes of the kit have its name before their own.
fn scene_name(name: &str) -> String {
    pretty_name(name.strip_prefix("kit-").unwrap_or(name))
}

fn console_note(console: &str, freecam: bool, memory_gb: f64) -> &'static str {
    match console {
        "series-x" if memory_gb > 0.0 && memory_gb < 12.5 => "With 12 GB of graphics memory or less the game can crash",
        "series-x" => "16 GB of graphics memory recommended",
        "" if !freecam => "The kit chooses the console",
        _ => "12 GB of graphics memory recommended",
    }
}

/// Why the test cannot start.
fn blocked(snapshot: &Value, build: Option<&Value>) -> Option<String> {
    let freecam = active_kit(snapshot).key == "freecam";
    let runner = &snapshot["freecam"]["runner"];
    let presentmon = s(snapshot, "presentmonProblem");
    let why = match build {
        _ if s(obj(snapshot, "project"), "game").trim().is_empty() => "Choose the game file in Settings first.",
        None => "Add a build on the Builds page first.",
        Some(card) if bool_at(card, "blocked") => "This build is blocked. Choose another one.",
        _ if freecam && runner["ok"] == false => runner["message"].as_str().unwrap_or("The flight program is missing."),
        _ if !freecam && !presentmon.is_empty() => presentmon,
        _ => return None,
    };
    Some(why.to_string())
}

fn length_words(seconds: Option<f64>) -> String {
    let each = match seconds {
        Some(seconds) if seconds >= 90.0 => format!("Two passes of {:.0} minutes, plus loading.\n", seconds / 60.0),
        Some(seconds) => format!("Two passes of {seconds:.0} seconds, plus loading.\n"),
        None => String::new(),
    };
    each + "Leave the PC alone until it ends."
}

/// The row of this build with this kind of kit, and whether it is paused.
fn queue_row(queue: &[Value], slug: &str, freecam: bool) -> Option<(String, bool)> {
    queue.iter().find(|row| s(row, "slug") == slug && s(row, "testKitKey").eq_ignore_ascii_case("freecam") == freecam)
        .map(|row| (s(row, "id").to_string(), bool_at(row, "paused")))
}

fn live_number(live: &Value, key: &str) -> Option<f32> {
    num(live, key).map(|value| value as f32)
}

/// One question with its answer. A click anywhere on it opens the list.
fn choice_row(ui: &mut Ui, p: &Palette, label: &str, value: &str, note: &str, options: impl FnOnce(&mut Ui)) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 78.0), Sense::click());
    let lit = response.hovered() || response.has_focus();
    let painter = ui.painter();
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, p.border_soft));
    painter.text(rect.left_center(), Align2::LEFT_CENTER, label, theme::regular(14.0), p.muted);
    let change = painter.text(rect.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER, "Change", theme::semibold(13.5), if lit { p.text } else { p.accent_text });
    let words = Rect::from_min_max(pos2(rect.left() + 112.0, rect.top() + 15.0), pos2(change.left() - 12.0, rect.bottom()));
    let mut words = ui.new_child(UiBuilder::new().max_rect(words).layout(Layout::top_down(Align::Min)));
    words.spacing_mut().item_spacing.y = 3.0;
    words.add(Label::new(RichText::new(value).font(theme::semibold(20.0)).color(p.text)).truncate().selectable(false));
    words.add(Label::new(RichText::new(note).font(theme::regular(12.5)).color(p.muted)).truncate().selectable(false));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, format!("{label}: {value}")));
    let list = Id::new(("start_choice", label));
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(list));
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    egui::popup_below_widget(ui, list, &response, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        egui::ScrollArea::vertical().max_height(300.0).show(ui, options);
    });
}

fn option(ui: &mut Ui, p: &Palette, chosen: bool, label: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), theme::mix(p.card, p.text, 0.08));
    }
    let color = if chosen { p.accent_text } else { p.text };
    ui.painter_at(rect).text(rect.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, label, theme::regular(13.5), color);
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, chosen, label));
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn start_button(ui: &mut Ui, p: &Palette, enabled: bool) -> bool {
    let words = ui.painter().layout_no_wrap("Start the test".to_string(), theme::semibold(17.0), p.text);
    let size = vec2(words.size().x + 78.0, 54.0);
    let response = ui.add_enabled(enabled, |ui: &mut Ui| ui.allocate_response(size, Sense::click()));
    let rect = response.rect;
    let colors = p.action(ButtonKind::Primary, ActionState::of(&response));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(27), colors.fill);
    if response.has_focus() {
        painter.rect_stroke(rect.expand(3.0), CornerRadius::same(30), Stroke::new(1.5_f32, p.accent_text), egui::StrokeKind::Outside);
    }
    let tip = pos2(rect.left() + 38.0, rect.center().y);
    painter.add(Shape::convex_polygon(vec![tip + vec2(-9.0, -6.0), tip, tip + vec2(-9.0, 6.0)], colors.text, Stroke::NONE));
    painter.galley_with_override_text_color(pos2(rect.left() + 50.0, rect.center().y - words.size().y * 0.5), words, colors.text);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Start the test"));
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// `slow` is `None` for the head of the table.
fn scene_row(ui: &mut Ui, p: &Palette, [name, fps, low]: [&str; 3], slow: Option<bool>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let (font, color) = if slow.is_some() { (theme::semibold(13.0), p.text) } else { (theme::regular(12.5), p.muted) };
    let numbers = rect.right() - 74.0;
    painter.with_clip_rect(rect.with_max_x(numbers - 60.0)).text(rect.left_center(), Align2::LEFT_CENTER, name, font.clone(), color);
    painter.text(pos2(numbers, rect.center().y), Align2::RIGHT_CENTER, fps, font.clone(), color);
    painter.text(rect.right_center(), Align2::RIGHT_CENTER, low, theme::regular(font.size), if slow == Some(true) { p.red } else { p.muted });
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0_f32, if slow.is_some() { p.border_soft } else { p.border }));
}

/// The frame rate of each second, with a dashed line at the goal of 60. `series` is empty until it was read.
fn fps_graph(ui: &mut Ui, p: &Palette, series: &Value) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    let points: Vec<(f32, f32)> = series.as_array().into_iter().flatten()
        .filter_map(|point| Some((point[0].as_f64()? as f32, point[1].as_f64()? as f32))).collect();
    let Some(&(end, _)) = points.last().filter(|_| points.len() > 1) else {
        let words = if series.is_null() { "Reading the frame times..." } else { "No frame times were kept for this flight." };
        painter.text(rect.center(), Align2::CENTER_CENTER, words, theme::regular(12.5), p.muted);
        return;
    };
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 8.0), rect.max - vec2(48.0, 22.0));
    let most = points.iter().fold(60.0_f32, |most, point| most.max(point.1)) * 1.04;
    let at = |time: f32, fps: f32| pos2(plot.left() + time / end * plot.width(), plot.bottom() - fps / most * plot.height());
    let small = theme::regular(11.5);
    let step = if most > 130.0 { 60 } else { 20 };
    for fps in (0..=most as i32).step_by(step) {
        let y = at(0.0, fps as f32).y;
        let line = Stroke::new(1.0_f32, p.border_soft);
        if fps == 60 {
            let goal = Stroke::new(1.0_f32, p.border);
            painter.extend(Shape::dashed_line(&[pos2(plot.left(), y), pos2(plot.right(), y)], goal, 4.0, 4.0));
        } else {
            painter.hline(plot.x_range(), y, line);
        }
        let words = if fps == 60 { "60 fps".to_string() } else { fps.to_string() };
        painter.text(pos2(plot.right() + 8.0, y), Align2::LEFT_CENTER, words, small.clone(), p.muted);
    }
    let step = [10, 30, 60, 120, 300, 600].into_iter().find(|step| end / *step as f32 <= 5.0).unwrap_or(1800);
    for second in (0..=end as usize).step_by(step) {
        let x = at(second as f32, 0.0).x;
        let align = if second == 0 { Align2::LEFT_BOTTOM } else { Align2::CENTER_BOTTOM };
        painter.text(pos2(x, rect.bottom()), align, clock(second as f32), small.clone(), p.muted);
    }
    painter.add(Shape::line(points.iter().map(|(time, fps)| at(*time, *fps)).collect(), Stroke::new(1.6_f32, p.frames_a)));
    let Some(pointer) = response.hover_pos().filter(|pos| plot.expand(4.0).contains(*pos)) else { return; };
    let time = (pointer.x - plot.left()) / plot.width() * end;
    let nearest = points.iter().min_by(|a, b| (a.0 - time).abs().total_cmp(&(b.0 - time).abs()));
    if let Some(&(time, fps)) = nearest {
        let dot = at(time, fps);
        painter.vline(dot.x, plot.y_range(), Stroke::new(1.0_f32, p.border));
        painter.circle(dot, 3.5, p.frames_a, Stroke::new(1.5_f32, Color32::from_black_alpha(160)));
        response.on_hover_text_at_pointer(format!("{fps:.0} fps at {}", clock(time)));
    }
}

fn clock(seconds: f32) -> String {
    format!("{}:{:02}", seconds as u32 / 60, seconds as u32 % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ready() -> Value {
        json!({
            "project": {"game": "D:/game.exe", "testKit": FREECAM, "testKitKey": "freecam", "testKitOptions": [FREECAM, "Activity Kit"]},
            "settings": {"theme": "m"}, "themes": [{"id": "m", "style": "macabre", "vars": {}}],
            "builds": [{"slug": "a", "name": "Alpha", "installed": true}],
            "freecam": {"runner": {"ok": true}, "route": "k.json", "routes": [{"file": "k.json", "name": "city-kit", "track": true, "zones": 7, "seconds": 366.0}],
                "history": [
                    {"dir": "", "slug": "a", "build": "Other PC", "console": "series-x", "imported": {"from": "a.zip"}, "measured": {"fps": 99.0}},
                    {"dir": "", "slug": "a", "build": "Alpha", "console_label": "Series S", "measured": {"fps": 37.72, "low_1pct_fps": 8.4,
                        "passes": [{"index": 1, "name": "kit-flight", "fps": 45.5, "low_1pct_fps": 27.9}]}}
                ]}
        })
    }

    #[test]
    fn the_button_says_what_is_missing() {
        let state = ready();
        let build = &state["builds"][0];
        assert_eq!(blocked(&state, Some(build)), None);
        assert!(blocked(&state, None).unwrap().contains("Add a build"));
        assert!(blocked(&state, Some(&json!({"blocked": true}))).unwrap().contains("blocked"));
        let with = |path: &str, value: Value| { let mut state = ready(); *state.pointer_mut(path).unwrap() = value; blocked(&state, Some(build)) };
        assert!(with("/project/game", json!(" ")).unwrap().contains("Settings"));
        assert_eq!(with("/freecam/runner", json!({"ok": false, "message": "Gone."})).unwrap(), "Gone.");
        // PresentMon matters to the kit only.
        let mut state = ready();
        state["presentmonProblem"] = json!("PresentMon is missing.");
        assert_eq!(blocked(&state, Some(build)), None);
        state["project"] = json!({"game": "D:/game.exe", "testKit": "Activity Kit", "testKitKey": "standard"});
        assert_eq!(blocked(&state, Some(build)).unwrap(), "PresentMon is missing.");
    }

    #[test]
    fn the_test_uses_the_row_of_its_own_kit() {
        let queue = [
            json!({"id": "1", "slug": "a", "testKitKey": "standard"}),
            json!({"id": "2", "slug": "b", "testKitKey": "freecam"}),
            json!({"id": "3", "slug": "a", "testKitKey": "freecam", "paused": true}),
        ];
        assert_eq!(queue_row(&queue, "a", true), Some(("3".to_string(), true)));
        assert_eq!(queue_row(&queue, "a", false), Some(("1".to_string(), false)));
        assert_eq!(queue_row(&queue, "b", false), None);
    }

    #[test]
    fn the_notes_tell_what_is_known() {
        let state = ready();
        let history = state["freecam"]["history"].as_array().unwrap();
        assert_eq!(build_note(&state["builds"][0], history), "Last result: 37.7 fps on Series S");
        assert_eq!(build_note(&json!({"slug": "b", "installed": true}), history), "No result yet");
        assert!(build_note(&json!({"slug": "a"}), history).starts_with("Not built"));
        assert_eq!(route_name(&state["freecam"]["routes"][0]), "City Kit, 7 scenes");
        assert_eq!(route_name(&json!({"name": "meridian-kit"})), "Macabre Kit");
        assert_eq!((scene_name("kit-plane-crash"), scene_name("city")), ("Plane Crash".to_string(), "City".to_string()));
        assert!(length_words(Some(366.0)).starts_with("Two passes of 6 minutes"));
        assert!(console_note("series-x", true, 12.0).contains("crash") && !console_note("series-x", true, 15.9).contains("crash"));
    }

    #[test]
    fn a_click_on_a_row_opens_its_list_and_chooses() {
        let ctx = egui::Context::default();
        theme::setup_fonts(&ctx);
        let p = Palette::soft_dark();
        let frame = |at: egui::Pos2, pressed: Option<bool>| {
            let mut events = vec![egui::Event::PointerMoved(at)];
            events.extend(pressed.map(|pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }));
            let (mut place, mut chosen) = (None, false);
            let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 500.0)));
            let _ = ctx.run(egui::RawInput { events, screen_rect, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| choice_row(ui, &p, "Build", "Alpha", "No result yet", |ui| {
                    place = Some(ui.cursor().min + vec2(20.0, 15.0));
                    chosen |= option(ui, &p, false, "Beta");
                }));
            });
            (place, chosen)
        };
        let row = pos2(300.0, 40.0);
        frame(row, None);
        frame(row, Some(true));
        assert!(frame(row, None).0.is_none());
        frame(row, Some(false));
        let list = frame(row, None).0.expect("the list is open");
        frame(list, None);
        frame(list, Some(true));
        assert!(frame(list, Some(false)).1);
        frame(row, None);
        assert!(frame(row, None).0.is_none(), "it closes with the choice");
    }
}
