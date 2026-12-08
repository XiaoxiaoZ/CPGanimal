//! The 3D viewer: the creatures of a folder racing side by side, each in its
//! own lane. Drag to turn the camera around, scroll to zoom; the camera
//! follows the race. Drawn with egui's painter: every box face is a shaded
//! polygon, farthest first.

use cpg_arena::creature::Rules;
use cpg_arena_3d::creature3::{load_folder, Entry3};
use cpg_arena_3d::environment::{describe, environment, new_seed};
use cpg_arena_3d::sim3::{corners, height_at, load_rules, rules3d, World3, LANE};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};
use rapier3d::prelude::{Rotation, Vector};
use std::collections::HashSet;
use std::path::PathBuf;

const PALETTE: [[u8; 3]; 8] = [[230, 120, 40], [60, 150, 230], [90, 190, 90], [210, 80, 160], [240, 200, 50], [150, 110, 220], [60, 200, 190], [220, 70, 70]];

pub struct Viewer {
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
}

impl Viewer {
    pub fn new(folder: PathBuf) -> Self {
        let mut v = Self {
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
        // Far enough back to see every lane.
        self.dist = self.dist.max(2.5 + creatures.len() as f32 * LANE as f32 * 0.9);
    }

    /// The folder's rules on the chosen track.
    fn race_rules(&self) -> Rules {
        if self.seeded { environment(&self.rules, self.seed) } else { self.rules.clone() }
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
            ui.label("Folder");
            let r = ui.add(egui::TextEdit::singleline(&mut self.folder_text).desired_width(260.0));
            if ui.button("Load").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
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
                        let parts = c.parts().len();
                        if ui.checkbox(&mut on, RichText::new(&c.name).strong()).changed() {
                            if on {
                                self.selected.insert(e.path.clone());
                            } else {
                                self.selected.remove(&e.path);
                            }
                            changed = true;
                        }
                        ui.label(RichText::new(format!("{file} · {parts} boxes")).small().weak());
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
        ui.heading("Race");
        ui.label(format!("Go forward as far as possible in {:.0} s.", self.rules.race_time));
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
        let mut order: Vec<(usize, f64)> = (0..w.racers.len()).map(|k| (k, w.progress(k))).collect();
        order.sort_by(|a, b| b.1.total_cmp(&a.1));
        egui::Grid::new("standings").striped(true).show(ui, |ui| {
            for (rank, (k, d)) in order.iter().enumerate() {
                ui.label(format!("{}", rank + 1));
                ui.colored_label(self.colors[*k], &w.racers[*k].name);
                ui.label(format!("{d:.2} m"));
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Drag to turn the camera, scroll to zoom.").small().weak());
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::drag());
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
        let goal = Vector::new(lead as f32 - 1.0, height_at(&w.terrain, lead as f32 - 1.0) + 0.25, 0.0);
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
        let boxes = w.boxes();
        // Shadows on the ground, then the boxes, farthest face first.
        let light = Vector::new(-0.35, -1.0, -0.25).normalize();
        for b in &boxes {
            let q = Rotation::from_xyzw(b.rotation[0], b.rotation[1], b.rotation[2], b.rotation[3]);
            let on_ground: Vec<[f32; 2]> = corners(b.half)
                .iter()
                .map(|k| {
                    let p = Vector::from(b.center) + q * *k;
                    let g = p + light * ((p.y - height_at(terrain, p.x)) / -light.y);
                    [g.x, g.z]
                })
                .collect();
            let pts: Option<Vec<Pos2>> = hull(on_ground).iter().map(|g| cam.project(Vector::new(g[0], height_at(terrain, g[0]) + 0.004, g[1])).map(|p| p.0)).collect();
            if let Some(pts) = pts.filter(|p| p.len() >= 3) {
                painter.add(Shape::convex_polygon(pts, Color32::from_black_alpha(70), Stroke::NONE));
            }
        }
        let mut faces: Vec<(f32, Vec<Pos2>, Color32)> = Vec::new();
        for b in &boxes {
            let q = Rotation::from_xyzw(b.rotation[0], b.rotation[1], b.rotation[2], b.rotation[3]);
            let center = Vector::from(b.center);
            let world: Vec<Vector> = corners(b.half).iter().map(|k| center + q * *k).collect();
            let base = self.colors[b.racer];
            for axis in 0..3 {
                for side in [0usize, 1] {
                    let mut normal = Vector::ZERO;
                    normal[axis] = if side == 1 { 1.0 } else { -1.0 };
                    let normal = q * normal;
                    let bit = 1 << axis;
                    let (u, v) = ((1 << ((axis + 1) % 3)), (1 << ((axis + 2) % 3)));
                    let idx = [0, u, u | v, v].map(|k| k | if side == 1 { bit } else { 0 });
                    let mid = idx.iter().map(|&i| world[i]).sum::<Vector>() / 4.0;
                    if (cam.tilt * normal).dot(cam.eye - cam.view(mid)) <= 0.0 {
                        continue;
                    }
                    let pts: Option<Vec<Pos2>> = idx.iter().map(|&i| cam.project(world[i]).map(|p| p.0)).collect();
                    let Some(pts) = pts else { continue };
                    let lit = 0.38 + 0.62 * normal.dot(-light).max(0.0);
                    faces.push(((cam.view(mid) - cam.eye).dot(cam.fwd), pts, shade(base, lit)));
                }
            }
        }
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, pts, color) in faces {
            // A face seen almost edge-on is a sliver: not worth drawing. The
            // edges are separate lines: a polygon's stroke would spike at its
            // sharp corners.
            let area = (0..4).map(|i| pts[i].x * pts[(i + 1) % 4].y - pts[(i + 1) % 4].x * pts[i].y).sum::<f32>().abs() / 2.0;
            if area < 1.0 {
                continue;
            }
            painter.add(Shape::convex_polygon(pts.clone(), color, Stroke::NONE));
            for i in 0..4 {
                painter.line_segment([pts[i], pts[(i + 1) % 4]], Stroke::new(1.0, shade(color, 0.6)));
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

const HAZE: Color32 = Color32::from_rgb(150, 178, 140);
/// Nearest distance the camera draws (m).
const NEAR: f32 = 0.1;

fn shade(c: Color32, f: f32) -> Color32 {
    let s = |v: u8| ((v as f32 * f).round().clamp(0.0, 255.0)) as u8;
    Color32::from_rgb(s(c.r()), s(c.g()), s(c.b()))
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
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
struct Camera {
    eye: Vector,
    fwd: Vector,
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
    fn new(target: Vector, yaw: f32, pitch: f32, dist: f32, rect: Rect, tilt: Rotation) -> Self {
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
    fn project(&self, p: Vector) -> Option<(Pos2, f32)> {
        let d = self.view(p) - self.eye;
        let z = d.dot(self.fwd);
        (z > NEAR).then(|| (self.center + Vec2::new(d.dot(self.right) / z * self.focal, -d.dot(self.up) / z * self.focal), z))
    }

    /// A line on the screen: the part of a..b in front of the camera.
    fn segment(&self, a: Vector, b: Vector) -> Option<[Pos2; 2]> {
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
