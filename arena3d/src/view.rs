//! The 3D viewer: the creatures of a folder racing side by side, each in its
//! own lane. Drag to turn the camera around, scroll to zoom; the camera
//! follows the race. Drawn with egui's painter: every box face is a shaded
//! polygon, farthest first. A creature (or a URDF robot) can be trained here
//! with a button: the training runs in the background, and the trained one
//! is saved next to it and raced against it.

use crate::design::Design;
use cpg_arena::creature::Rules;
use cpg_arena_3d::creature3::{load_folder, Entry3};
use cpg_arena_3d::environment::{describe, environment, new_seed};
use cpg_arena_3d::sim3::{height_at, load_rules, rules3d, World3, DRAW_RADIUS, LANE};
use cpg_arena_3d::train::{auto_train, trained_name, trained_path, with_meta, AutoStatus, Effort, Level, Limit, Task};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};
use rapier3d::prelude::{Rotation, Vector};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const PALETTE: [[u8; 3]; 8] = [[230, 120, 40], [60, 150, 230], [90, 190, 90], [210, 80, 160], [240, 200, 50], [150, 110, 220], [60, 200, 190], [220, 70, 70]];

/// What the window shows: the race (and training), or the design of an animal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Race,
    Design,
}

pub struct Viewer {
    mode: Mode,
    design: Design,
    folder: PathBuf,
    folder_text: String,
    rules: Rules,
    entries: Vec<Entry3>,
    selected: HashSet<PathBuf>,
    /// The track: the folder's own (its arena.toml, else flat), or the environment of a seed.
    seeded: bool,
    seed: u64,
    world: Option<World3>,
    colors: Vec<Color32>,
    running: bool,
    paused: bool,
    speed: f32,
    accumulator: f64,
    /// Camera around its target: turned `yaw` around the vertical, raised `pitch`, `dist` away.
    yaw: f32,
    pitch: f32,
    dist: f32,
    target: Option<Vector>,
    /// Automatic training: of which creature, for what, how far, how long.
    train_pick: Option<PathBuf>,
    train_task: Task,
    train_level: Level,
    train_effort: Effort,
    training: Option<Training>,
    /// What the last training did.
    train_note: Option<(bool, String)>,
    /// The race scores everyone by the circles their tip draws, not by distance.
    score_circles: bool,
}

/// A training running in the background.
struct Training {
    name: String,
    source: PathBuf,
    started: Instant,
    status: Arc<Mutex<Option<AutoStatus>>>,
    stop: Arc<AtomicBool>,
    /// Where it was saved and what it does now, or what went wrong.
    done: Arc<Mutex<Option<Result<(PathBuf, String), String>>>>,
    thread: std::thread::JoinHandle<()>,
}

impl Viewer {
    pub fn new(folder: PathBuf) -> Self {
        let mut v = Self {
            mode: Mode::Race,
            design: Design::new(),
            folder_text: folder.display().to_string(),
            folder,
            rules: Rules::default(),
            entries: Vec::new(),
            selected: HashSet::new(),
            seeded: false,
            seed: new_seed(),
            world: None,
            colors: Vec::new(),
            running: false,
            paused: false,
            speed: 1.0,
            accumulator: 0.0,
            yaw: 1.25,
            pitch: 0.38,
            dist: 4.5,
            target: None,
            train_pick: None,
            train_task: Task::Race,
            train_level: Level::Body,
            train_effort: Effort::Normal,
            training: None,
            train_note: None,
            score_circles: false,
        };
        v.load();
        v
    }

    fn load(&mut self) {
        self.rules = load_rules(&self.folder).unwrap_or_else(|_| rules3d());
        self.entries = load_folder(&self.folder, &self.rules);
        self.selected = self.entries.iter().filter(|e| e.creature.is_ok()).map(|e| e.path.clone()).collect();
        self.reset();
    }

    /// The ticked creatures at the start line, waiting.
    fn reset(&mut self) {
        let mut creatures = Vec::new();
        self.colors.clear();
        for (i, e) in self.entries.iter().enumerate() {
            if let (Ok(c), true) = (&e.creature, self.selected.contains(&e.path)) {
                let rgb = c.color.unwrap_or(PALETTE[i % PALETTE.len()]);
                self.colors.push(Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                creatures.push(c.clone());
            }
        }
        let rules = self.race_rules();
        self.world = (!creatures.is_empty()).then(|| World3::race(&creatures, &rules));
        self.running = false;
        self.accumulator = 0.0;
        self.target = None;
        if !creatures.is_empty() && creatures.iter().all(|c| c.fixed) {
            // Arms: in front of them, near, to see their circles.
            (self.yaw, self.pitch, self.dist) = (0.5, 0.3, 1.4 + creatures.len() as f32 * LANE as f32 * 0.55);
        } else {
            // Far enough back to see every lane.
            self.dist = self.dist.max(2.5 + creatures.len() as f32 * LANE as f32 * 0.9);
        }
    }

    /// The folder's rules on the chosen track.
    fn race_rules(&self) -> Rules {
        if self.seeded { environment(&self.rules, self.seed) } else { self.rules.clone() }
    }

    /// Open an animal's file in the design view, its segment `select` shown.
    pub fn design(&mut self, file: &std::path::Path, select: Option<usize>) {
        self.mode = Mode::Design;
        self.design.open(file, &self.rules);
        self.design.select(select);
    }

    /// Choose the track: the folder's own (None) or an environment seed.
    pub fn set_track(&mut self, seed: Option<u64>) {
        (self.seeded, self.seed) = (seed.is_some(), seed.unwrap_or(self.seed));
        self.reset();
    }

    /// Back to the start line, and go.
    pub fn start(&mut self) {
        self.reset();
        self.running = true;
    }

    fn advance(&mut self, dt: f64) {
        let Some(w) = &mut self.world else { return };
        if !self.running || self.paused || w.time >= self.rules.race_time {
            self.accumulator = 0.0;
            return;
        }
        self.accumulator += dt * self.speed as f64;
        let mut budget = 240;
        while self.accumulator >= self.rules.dt && budget > 0 && w.time < self.rules.race_time {
            self.accumulator -= self.rules.dt;
            budget -= 1;
            w.step();
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("CPG Arena 3D");
            ui.separator();
            ui.selectable_value(&mut self.mode, Mode::Race, RichText::new("🏁 Race").size(15.0)).on_hover_text("Race the animals, and train them");
            ui.selectable_value(&mut self.mode, Mode::Design, RichText::new("✏ Design").size(15.0)).on_hover_text("An animal's file and its shape side by side");
            ui.separator();
            ui.label("Folder");
            let r = ui.add(egui::TextEdit::singleline(&mut self.folder_text).desired_width(260.0));
            if ui.button("⟳ Reload").on_hover_text("Read the folder again: after you changed a file").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                self.folder = PathBuf::from(&self.folder_text);
                self.load();
            }
            if ui.button("Browse…").clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_directory(&self.folder).pick_folder() {
                    self.folder_text = dir.display().to_string();
                    self.folder = dir;
                    self.load();
                }
            }
            if self.mode == Mode::Design {
                return;
            }
            ui.separator();
            if ui.add_enabled(self.world.is_some(), egui::Button::new("▶ Start race")).clicked() {
                self.start();
            }
            if ui.button(if self.paused { "▶ Play" } else { "⏸ Pause" }).clicked() {
                self.paused = !self.paused;
            }
            ui.add(egui::Slider::new(&mut self.speed, 0.25..=8.0).logarithmic(true).text("speed"));
        });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Creatures");
        ui.label(RichText::new(self.folder.display().to_string()).small().weak());
        let mut changed = false;
        egui::ScrollArea::vertical().max_height(ui.available_height() * 0.5).show(ui, |ui| {
            for e in &self.entries {
                let file = e.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
                match &e.creature {
                    Ok(c) => {
                        let mut on = self.selected.contains(&e.path);
                        let what = match &c.robot {
                            Some(r) => format!("URDF, {} links, {} joints", r.bodies.len(), r.joints.len()),
                            None => format!("{} boxes", c.body_count()),
                        };
                        if ui.checkbox(&mut on, RichText::new(&c.name).strong()).changed() {
                            if on {
                                self.selected.insert(e.path.clone());
                            } else {
                                self.selected.remove(&e.path);
                            }
                            changed = true;
                        }
                        ui.label(RichText::new(format!("{file} · {what}")).small().weak());
                    }
                    Err(errs) => {
                        ui.colored_label(Color32::LIGHT_RED, format!("⚠ {file}"));
                        for m in errs {
                            ui.label(RichText::new(m).small().color(Color32::LIGHT_RED));
                        }
                    }
                }
            }
        });
        if changed {
            self.reset();
        }
        ui.separator();
        self.train_panel(ui);
        ui.separator();
        ui.heading("Race");
        ui.horizontal(|ui| {
            ui.label("Score");
            ui.selectable_value(&mut self.score_circles, false, "distance").on_hover_text("How far forward each one goes");
            ui.selectable_value(&mut self.score_circles, true, "circles drawn").on_hover_text("The circles each one's tip draws (the far end of its last part), around where the tip starts");
        });
        ui.label(if self.score_circles {
            format!("Draw circles with the tip, as many as possible in {:.0} s (at most one a second counts).", self.rules.race_time)
        } else {
            format!("Go forward as far as possible in {:.0} s.", self.rules.race_time)
        });
        let before = (self.seeded, self.seed);
        ui.horizontal(|ui| {
            ui.label("Track");
            ui.selectable_value(&mut self.seeded, false, "flat").on_hover_text("The folder's track: its arena.toml, else flat ground");
            ui.selectable_value(&mut self.seeded, true, "environment seed").on_hover_text("Hills, slope and friction from one number, the same track as that seed in 2D");
        });
        if self.seeded {
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.seed).range(0..=9999));
                if ui.button("new").clicked() {
                    self.seed = new_seed();
                }
            });
        }
        if (self.seeded, self.seed) != before {
            self.reset();
        }
        ui.label(RichText::new(describe(&self.race_rules())).small().weak());
        let Some(w) = &self.world else {
            ui.label("Tick creatures above.");
            return;
        };
        ui.label(format!("t = {:.1} / {:.0} s", w.time, self.rules.race_time));
        let circles = self.score_circles;
        let score = |k: usize| if circles { w.racers[k].drawn.abs() } else { w.progress(k) };
        let mut order: Vec<(usize, f64)> = (0..w.racers.len()).map(|k| (k, score(k))).collect();
        order.sort_by(|a, b| b.1.total_cmp(&a.1));
        egui::Grid::new("standings").striped(true).show(ui, |ui| {
            for (rank, (k, d)) in order.iter().enumerate() {
                ui.label(format!("{}", rank + 1));
                ui.colored_label(self.colors[*k], &w.racers[*k].name);
                ui.label(if circles { format!("{d:.1} circles") } else { format!("{d:.2} m") });
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Drag to turn the camera, scroll to zoom.").small().weak());
    }

    /// Train a creature with a button: pick it, the task, how much may
    /// change and for how long; it trains in the background.
    fn train_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Train");
        self.poll_training();
        if let Some(t) = &self.training {
            let status = t.status.lock().unwrap().clone();
            let secs = t.started.elapsed().as_secs();
            ui.label(format!("Training {} …", t.name));
            match status {
                Some(s) => {
                    ui.add(egui::ProgressBar::new(s.done() as f32).show_percentage());
                    let stage = if s.stages > 1 { format!("step {} of {}: ", s.stage + 1, s.stages) } else { String::new() };
                    ui.label(format!("{stage}its {}", s.what));
                    ui.label(format!("best so far {:.2} {}", s.best, self.train_task.unit()));
                }
                None => {
                    ui.add(egui::ProgressBar::new(0.0).show_percentage());
                }
            }
            ui.label(RichText::new(format!("{}:{:02} so far", secs / 60, secs % 60)).small().weak());
            if t.stop.load(Ordering::Relaxed) {
                ui.label("Stopping: checking the best so far …");
            } else if ui.button("■ Stop (keep the best so far)").clicked() {
                t.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let ok: Vec<(PathBuf, String, bool, bool)> = self.entries.iter().filter_map(|e| e.creature.as_ref().ok().map(|c| (e.path.clone(), c.name.clone(), c.robot.is_some(), c.fixed))).collect();
        if ok.is_empty() {
            ui.label("No creature to train in this folder.");
            return;
        }
        if !self.train_pick.as_ref().is_some_and(|p| ok.iter().any(|(q, _, _, _)| q == p)) {
            self.train_pick = Some(ok[0].0.clone());
        }
        let pick = self.train_pick.clone().unwrap_or_default();
        let (_, name, robot, _) = ok.iter().find(|(p, _, _, _)| *p == pick).cloned().unwrap_or_default();
        egui::Grid::new("train").num_columns(2).show(ui, |ui| {
            ui.label("Creature");
            egui::ComboBox::from_id_salt("train creature").selected_text(&name).width(150.0).show_ui(ui, |ui| {
                for (p, n, _, _) in &ok {
                    ui.selectable_value(&mut self.train_pick, Some(p.clone()), n);
                }
            });
            ui.end_row();
            ui.label("Task");
            egui::ComboBox::from_id_salt("train task").selected_text(task_text(self.train_task)).width(150.0).show_ui(ui, |ui| {
                for t in Task::ALL {
                    ui.selectable_value(&mut self.train_task, t, task_text(t));
                }
            });
            ui.end_row();
            ui.label("Change");
            if robot {
                ui.label("its movement").on_hover_text("A URDF robot's body is its file: change the file to change the body");
            } else {
                egui::ComboBox::from_id_salt("train level").selected_text(level_text(self.train_level)).width(150.0).show_ui(ui, |ui| {
                    for l in [Level::Brain, Level::Body, Level::Structure] {
                        ui.selectable_value(&mut self.train_level, l, level_text(l));
                    }
                });
            }
            ui.end_row();
            ui.label("Time");
            ui.horizontal(|ui| {
                for e in Effort::ALL {
                    ui.selectable_value(&mut self.train_effort, e, e.name()).on_hover_text(effort_text(e));
                }
            });
            ui.end_row();
        });
        if ui.button("🎓 Train automatically").on_hover_text("Tries thousands of versions, each from a few starts, and keeps the best; saved next to it as <name>-<task>.toml").clicked() {
            self.start_training(pick);
        }
        if let Some((good, note)) = &self.train_note {
            ui.label(RichText::new(note).color(if *good { Color32::from_rgb(120, 200, 120) } else { Color32::LIGHT_RED }));
        }
    }

    fn start_training(&mut self, source: PathBuf) {
        let Some(Ok(c)) = self.entries.iter().find(|e| e.path == source).map(|e| e.creature.clone()) else { return };
        let (task, level, effort, rules) = (self.train_task, self.train_level, self.train_effort, self.race_rules());
        let status = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(Mutex::new(None));
        let (s, st, d) = (status.clone(), stop.clone(), done.clone());
        let src = source.clone();
        let thread = std::thread::spawn(move || {
            let result = auto_train(&c, std::slice::from_ref(&rules), task, level, Limit::Seconds(effort.seconds()), 1, |p| {
                *s.lock().unwrap() = Some(p.clone());
                !st.load(Ordering::Relaxed)
            });
            let out = trained_path(&src, task);
            let unit = task.unit();
            let mut best = result.creature;
            best.name = trained_name(&c.name, task);
            let note = if result.check.value() > result.before.value() {
                format!(
                    "{}: {:.2} {unit} on average from new starts ({:.2} at worst); before: {:.2} {unit}.",
                    best.name, result.check.mean, result.check.worst, result.before.mean
                )
            } else {
                format!("{}: training found nothing better ({:.2} {unit} on average): try longer, or change the body.", best.name, result.before.mean)
            };
            let saved = with_meta(best, &format!("3d {} auto {}", task.name(), effort.name()), result.check.mean, result.evaluations).save(&out);
            *d.lock().unwrap() = Some(saved.map(|_| (out, note)));
        });
        self.train_note = None;
        let name = self.entries.iter().find(|e| e.path == source).and_then(|e| e.creature.as_ref().ok()).map_or(String::new(), |c| c.name.clone());
        self.training = Some(Training { name, source, started: Instant::now(), status, stop, done, thread });
    }

    /// A training that has finished: read the folder again and race the
    /// trained creature against the one it came from.
    fn poll_training(&mut self) {
        let Some(t) = &self.training else { return };
        let taken = t.done.lock().unwrap().take();
        let result = match taken {
            Some(r) => r,
            // Ended with no result: it crashed (on a robot the physics cannot take).
            None if t.thread.is_finished() => Err("the training stopped on an error: check the robot's file".to_string()),
            None => return,
        };
        let source = t.source.clone();
        self.training = None;
        match result {
            Ok((out, note)) => {
                let file = out.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
                let against = if out == source { "Racing it." } else { "Racing it against the one it came from." };
                self.train_note = Some((true, format!("Saved {file}. {note} {against}")));
                self.load();
                self.selected = [source, out.clone()].into_iter().filter(|p| self.entries.iter().any(|e| &e.path == p && e.creature.is_ok())).collect();
                self.train_pick = Some(out);
                self.score_circles = self.train_task == Task::Draw;
                self.start();
            }
            Err(e) => self.train_note = Some((false, format!("Not trained: {e}"))),
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::drag());
        let rect = resp.rect;
        let painter = painter.with_clip_rect(rect);
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw += d.x * 0.008;
            self.pitch = (self.pitch + d.y * 0.006).clamp(0.05, 1.45);
        }
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if resp.hovered() && scroll != 0.0 {
            self.dist = (self.dist * (-scroll * 0.002).exp()).clamp(0.8, 60.0);
        }
        let Some(w) = &self.world else {
            painter.rect_filled(rect, 0.0, Color32::from_rgb(40, 46, 60));
            painter.text(rect.center(), Align2::CENTER_CENTER, "No creature: tick some on the left, or open a folder.", FontId::proportional(18.0), Color32::from_gray(200));
            return;
        };
        // Follow the leader (smoothly), a little behind so the chasers show too.
        let n = w.racers.len();
        let lead = (0..n).map(|k| w.com(k)[0]).filter(|x| x.is_finite()).fold(0.0, f64::max);
        let arms = w.racers.iter().all(|r| r.fixed);
        let goal = if arms { Vector::new(0.3, 0.3, 0.0) } else { Vector::new(lead as f32 - 1.0, height_at(&w.terrain, lead as f32 - 1.0) + 0.25, 0.0) };
        let target = match self.target {
            Some(t) => t + (goal - t) * 0.08,
            None => goal,
        };
        self.target = Some(target);
        // The physics tilt gravity for a slope; the picture tilts the ground instead.
        let tilt = Rotation::from_rotation_z((w.rules.slope as f32).to_radians());
        let cam = Camera::new(target, self.yaw, self.pitch, self.dist, rect, tilt);
        let terrain = &w.terrain;

        // Sky down to the horizon, then the far ground.
        let horizon = (rect.center().y - cam.focal * self.pitch.tan()).clamp(rect.top(), rect.bottom());
        gradient(&painter, Rect::from_min_max(rect.min, Pos2::new(rect.right(), horizon)), Color32::from_rgb(110, 160, 220), Color32::from_rgb(200, 222, 240));
        painter.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), horizon), rect.max), 0.0, HAZE);

        let lanes = (n as f32 - 1.0) / 2.0 * LANE as f32 + LANE as f32 / 2.0;
        draw_ground(&painter, &cam, target, lanes, terrain);
        let pieces = w.pieces();
        // Shadows on the ground, then the shapes, farthest face first.
        let light = Vector::new(-0.35, -1.0, -0.25).normalize();
        for b in &pieces {
            let on_ground: Vec<[f32; 2]> = b
                .mesh
                .points
                .iter()
                .map(|k| {
                    let p = b.pose.transform_point(*k);
                    let g = p + light * ((p.y - height_at(terrain, p.x)) / -light.y);
                    [g.x, g.z]
                })
                .collect();
            let pts: Option<Vec<Pos2>> = hull(on_ground).iter().map(|g| cam.project(Vector::new(g[0], height_at(terrain, g[0]) + 0.004, g[1])).map(|p| p.0)).collect();
            if let Some(pts) = pts.filter(|p| p.len() >= 3) {
                painter.add(Shape::convex_polygon(pts, Color32::from_black_alpha(70), Stroke::NONE));
            }
        }
        let mut faces: Vec<(f32, Vec<Pos2>, Color32, bool)> = Vec::new();
        for b in &pieces {
            let base = self.colors[b.racer];
            for f in &b.mesh.polygons {
                let world: Vec<Vector> = f.iter().map(|k| b.pose.transform_point(*k)).collect();
                let normal = (world[1] - world[0]).cross(world[2] - world[0]).normalize_or_zero();
                let mid = world.iter().copied().sum::<Vector>() / world.len() as f32;
                if (cam.tilt * normal).dot(cam.eye - cam.view(mid)) <= 0.0 {
                    continue;
                }
                let pts: Option<Vec<Pos2>> = world.iter().map(|&p| cam.project(p).map(|p| p.0)).collect();
                let Some(pts) = pts else { continue };
                let lit = 0.38 + 0.62 * normal.dot(-light).max(0.0);
                faces.push(((cam.view(mid) - cam.eye).dot(cam.fwd), pts, shade(base, lit), b.mesh.edges));
            }
        }
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, pts, color, edges) in faces {
            // A face seen almost edge-on is a sliver: not worth drawing. The
            // edges are separate lines: a polygon's stroke would spike at its
            // sharp corners. Round shapes have no edges worth a line.
            let n = pts.len();
            let area = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum::<f32>().abs() / 2.0;
            if area < if edges { 1.0 } else { 0.05 } {
                continue;
            }
            painter.add(Shape::convex_polygon(pts.clone(), color, if edges { Stroke::NONE } else { Stroke::new(0.6, color) }));
            if edges {
                for i in 0..n {
                    painter.line_segment([pts[i], pts[(i + 1) % n]], Stroke::new(1.0, shade(color, 0.6)));
                }
            }
        }
        // When scoring circles: each one's circle to draw, and its tip.
        for (k, r) in w.racers.iter().enumerate().filter(|_| self.score_circles) {
            let base = *w.world.bodies[r.bodies[0]].rotation();
            let ring: Vec<Pos2> = (0..=48)
                .filter_map(|i| {
                    let a = i as f32 / 48.0 * std::f32::consts::TAU;
                    cam.project(r.tip_rest + base * Vector::new(0.0, DRAW_RADIUS * a.sin(), DRAW_RADIUS * a.cos())).map(|p| p.0)
                })
                .collect();
            painter.add(Shape::line(ring, Stroke::new(2.0, Color32::from_white_alpha(200))));
            if let Some((p, _)) = cam.project(w.tip(k)) {
                painter.circle(p, 4.5, self.colors[k], Stroke::new(1.5, Color32::WHITE));
            }
        }
        // Names over the creatures.
        for k in 0..n {
            let c = w.com(k);
            if let Some((p, _)) = cam.project(Vector::new(c[0] as f32, c[1] as f32 + 0.45, c[2] as f32)) {
                let galley = painter.layout_no_wrap(w.racers[k].name.clone(), FontId::proportional(14.0), Color32::WHITE);
                let r = Rect::from_center_size(p, galley.size()).expand2(Vec2::new(6.0, 2.0));
                painter.rect_filled(r, 4.0, Color32::from_black_alpha(150));
                painter.galley(r.min + Vec2::new(6.0, 2.0), galley, Color32::WHITE);
                painter.rect_filled(Rect::from_center_size(Pos2::new(r.left() - 8.0, r.center().y), Vec2::splat(10.0)), 2.0, self.colors[k]);
            }
        }
        let hud = format!("t = {:.1} / {:.0} s", w.time, self.rules.race_time);
        painter.text(rect.right_top() + Vec2::new(-12.0, 10.0), Align2::RIGHT_TOP, hud, FontId::proportional(18.0), Color32::from_gray(30));
    }
}

fn task_text(t: Task) -> &'static str {
    match t {
        Task::Race => "race: go far",
        Task::Upright => "upright: go far on its legs",
        Task::Stand => "stand: stay up when pushed",
        Task::Jump => "jump: high",
        Task::Turn => "turn around",
        Task::Draw => "draw: circles (a robot arm)",
    }
}

fn level_text(l: Level) -> &'static str {
    match l {
        Level::Brain => "its movement",
        Level::Body => "+ its body sizes",
        Level::Structure => "+ its body plan",
    }
}

fn effort_text(e: Effort) -> &'static str {
    match e {
        Effort::Quick => "A minute: a first try",
        Effort::Normal => "Five minutes: usually good",
        Effort::Long => "A quarter of an hour: the best"
    }
}

const HAZE: Color32 = Color32::from_rgb(150, 178, 140);
/// Nearest distance the camera draws (m).
const NEAR: f32 = 0.1;

pub(crate) fn shade(c: Color32, f: f32) -> Color32 {
    let s = |v: u8| ((v as f32 * f).round().clamp(0.0, 255.0)) as u8;
    Color32::from_rgb(s(c.r()), s(c.g()), s(c.b()))
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

pub(crate) fn gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// The ground around `target`: a chequered field over the hills (lit by how
/// they slope), fading into the haze, the lane lines, the start line and the
/// distances.
fn draw_ground(painter: &egui::Painter, cam: &Camera, target: Vector, lanes: f32, terrain: &[[f32; 2]]) {
    let reach = (cam.dist * 4.0).clamp(12.0, 60.0);
    let (x0, x1) = ((target.x - reach).floor() as i32, (target.x + reach).ceil() as i32);
    let (z0, z1) = ((-lanes - reach * 0.6).floor() as i32, (lanes + reach * 0.6).ceil() as i32);
    let (light, dark) = (Color32::from_rgb(120, 176, 96), Color32::from_rgb(104, 160, 84));
    // Hills need finer tiles along the track.
    let split = if terrain.is_empty() { 1 } else { 4 };
    let h = |x: f32| height_at(terrain, x);
    for x in x0..x1 {
        for part in 0..split {
            let (a, b) = (x as f32 + part as f32 / split as f32, x as f32 + (part + 1) as f32 / split as f32);
            let (ha, hb) = (h(a), h(b));
            // Facing the light (going down the hill, away from it) is brighter.
            let lit = (1.0 - 2.5 * (hb - ha) / (b - a)).clamp(0.7, 1.25);
            for z in z0..z1 {
                let quad = [Vector::new(a, ha, z as f32), Vector::new(b, hb, z as f32), Vector::new(b, hb, z as f32 + 1.0), Vector::new(a, ha, z as f32 + 1.0)];
                let pts: Option<Vec<Pos2>> = quad.iter().map(|p| cam.project(*p).map(|q| q.0)).collect();
                let Some(pts) = pts else { continue };
                let far = (cam.view(Vector::new((a + b) / 2.0, ha, z as f32 + 0.5)) - cam.eye).length() / (reach * 1.3);
                let base = shade(if (x + z).rem_euclid(2) == 0 { light } else { dark }, lit);
                painter.add(Shape::convex_polygon(pts, mix(base, HAZE, far * far), Stroke::NONE));
            }
        }
    }
    let line = |a: Vector, b: Vector, stroke: Stroke| {
        if let Some(s) = cam.segment(a, b) {
            painter.line_segment(s, stroke);
        }
    };
    let lift = 0.004;
    // Lane lines over the hills, the start line, and a mark every metre with its distance every 5.
    let mut z = -lanes;
    while z <= lanes + 1e-3 {
        for x in x0..x1 {
            for part in 0..split {
                let (a, b) = (x as f32 + part as f32 / split as f32, x as f32 + (part + 1) as f32 / split as f32);
                line(Vector::new(a, h(a) + lift, z), Vector::new(b, h(b) + lift, z), Stroke::new(1.5, Color32::from_white_alpha(150)));
            }
        }
        z += LANE as f32;
    }
    line(Vector::new(0.0, lift, -lanes), Vector::new(0.0, lift, lanes), Stroke::new(4.0, Color32::WHITE));
    for m in x0.max(1)..x1 {
        let y = h(m as f32) + lift;
        line(Vector::new(m as f32, y, -lanes - 0.15), Vector::new(m as f32, y, -lanes), Stroke::new(1.5, Color32::from_white_alpha(200)));
        if m % 5 == 0 {
            if let Some((p, _)) = cam.project(Vector::new(m as f32, y, -lanes - 0.35)) {
                painter.text(p, Align2::CENTER_CENTER, format!("{m} m"), FontId::proportional(13.0), Color32::from_gray(30));
            }
        }
    }
}

/// Convex hull of points in the plane (Andrew's monotone chain), counter-clockwise.
fn hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut out: Vec<[f32; 2]> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        let iter: Box<dyn Iterator<Item = &[f32; 2]>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// A pinhole camera looking at a target.
pub(crate) struct Camera {
    pub(crate) eye: Vector,
    pub(crate) fwd: Vector,
    right: Vector,
    up: Vector,
    focal: f32,
    center: Pos2,
    dist: f32,
    /// Turns the world of the physics (x along the track, gravity tilted on
    /// a slope) into the picture (the track tilted, gravity down).
    tilt: Rotation,
}

impl Camera {
    pub(crate) fn new(target: Vector, yaw: f32, pitch: f32, dist: f32, rect: Rect, tilt: Rotation) -> Self {
        let back = Vector::new(pitch.cos() * yaw.cos(), pitch.sin(), pitch.cos() * yaw.sin());
        let eye = tilt * target + back * dist;
        let fwd = -back;
        let right = fwd.cross(Vector::Y).normalize();
        let up = right.cross(fwd);
        Self { eye, fwd, right, up, focal: rect.height().min(rect.width() * 0.8) * 0.95, center: rect.center(), dist, tilt }
    }

    /// A point of the physics, in the picture.
    fn view(&self, p: Vector) -> Vector {
        self.tilt * p
    }

    /// Screen position and depth of a point, or None behind the camera.
    pub(crate) fn project(&self, p: Vector) -> Option<(Pos2, f32)> {
        let d = self.view(p) - self.eye;
        let z = d.dot(self.fwd);
        (z > NEAR).then(|| (self.center + Vec2::new(d.dot(self.right) / z * self.focal, -d.dot(self.up) / z * self.focal), z))
    }

    /// A line on the screen: the part of a..b in front of the camera.
    pub(crate) fn segment(&self, a: Vector, b: Vector) -> Option<[Pos2; 2]> {
        let (za, zb) = ((self.view(a) - self.eye).dot(self.fwd), (self.view(b) - self.eye).dot(self.fwd));
        let near = NEAR * 1.01;
        if za < near && zb < near {
            return None;
        }
        let cut = |p: Vector, q: Vector, zp: f32, zq: f32| if zp < near { p + (q - p) * ((near - zp) / (zq - zp)) } else { p };
        Some([self.project(cut(a, b, za, zb))?.0, self.project(cut(b, a, zb, za))?.0])
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dt = ctx.input(|i| i.stable_dt).min(0.1) as f64;
        self.advance(dt);
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        if self.mode == Mode::Design {
            let mut saved = false;
            egui::Panel::left("design text").resizable(true).default_size(420.0).show(ui, |ui| saved = self.design.text_panel(ui, &self.folder, &self.entries, &self.rules));
            egui::Panel::right("design info").resizable(true).default_size(360.0).show(ui, |ui| self.design.info_panel(ui, &self.rules));
            egui::CentralPanel::default().show(ui, |ui| self.design.canvas(ui));
            if saved {
                self.load();
            }
            return;
        }
        egui::Panel::left("side").resizable(true).default_size(250.0).show(ui, |ui| self.side_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.canvas(ui));
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hull_of_a_square_and_its_middle_is_the_square() {
        let h = hull(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 0.5], [1.0, 1.0], [0.0, 1.0]]);
        assert_eq!(h.len(), 4);
        assert!(!h.contains(&[0.5, 0.5]));
    }

    #[test]
    fn the_camera_sees_its_target_in_the_middle_and_the_track_going_right() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let cam = Camera::new(Vector::ZERO, 1.25, 0.38, 5.0, rect, Rotation::IDENTITY);
        let (p, _) = cam.project(Vector::ZERO).unwrap();
        assert!((p - rect.center()).length() < 1e-3);
        // Forward (+x) is to the right on the screen, up is up.
        assert!(cam.project(Vector::X).unwrap().0.x > p.x);
        assert!(cam.project(Vector::Y).unwrap().0.y < p.y);
        // Behind the camera: not drawn.
        assert!(cam.project(cam.eye - cam.fwd).is_none());
        // On an 8° slope the track still goes right, now a little up.
        let target = Vector::new(13.0, 0.5, 0.0);
        let cam = Camera::new(target, 1.25, 0.38, 5.0, rect, Rotation::from_rotation_z(8f32.to_radians()));
        let (p, _) = cam.project(target).unwrap();
        assert!((p - rect.center()).length() < 1e-2, "{p:?}");
        let (q, _) = cam.project(target + Vector::X).unwrap();
        assert!(q.x > p.x + 50.0 && q.y < p.y, "{p:?} -> {q:?}");
    }
}
