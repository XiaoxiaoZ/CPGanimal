//! The design view: a creature's file and its shape side by side, one to
//! one. Each `[[segment]]` of the file is one part: a box, the joint that
//! holds it to its parent, and how that joint moves. Click a part to find its
//! lines; put the cursor in a segment to see its part, its joint and its
//! axis. Change a number: the shape follows.

use crate::view::{gradient, shade, Camera};
use cpg_arena::creature::Rules;
use cpg_arena_3d::creature3::{Creature3, Entry3, Part};
use cpg_arena_3d::plan::{axis_frame, rest_pose, Shape3};
use eframe::egui::{self, text::CCursor, text::CCursorRange, text::LayoutJob, Align, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, TextFormat, Vec2};
use rapier3d::prelude::{Rotation, Vector};
use std::ops::Range;
use std::path::{Path, PathBuf};

const TEXT_ID: &str = "design text";

pub struct Design {
    pub path: Option<PathBuf>,
    text: String,
    /// The text as it is in the file.
    saved: String,
    /// The creature of the text (the last one that could be read).
    creature: Option<Creature3>,
    /// What is wrong with the text now.
    problems: Vec<String>,
    /// The segment shown.
    selected: Option<usize>,
    /// Put the cursor here (a character) and show it.
    jump_to: Option<usize>,
    last_cursor: Option<usize>,
    yaw: f32,
    pitch: f32,
    dist: f32,
    pub note: Option<(bool, String)>,
}

/// The fields of a segment, by what they describe: its box, its joint, and
/// how the joint moves.
const GROUPS: [(&str, &str, &[(&str, &str)]); 3] = [
    ("The part", "its box", &[("length", "size forward (m)"), ("width", "size up (m)"), ("depth", "size across (m); 0: as wide as `width`")]),
    (
        "Its joint",
        "where it is attached, and how it turns",
        &[
            ("parent", "the segment it hangs off"),
            ("attach", "where along the parent: −1 back end, 0 middle, 1 front end"),
            ("side", "where across the parent: −1 left side, 0 middle, 1 right side"),
            ("angle", "pointing up (+) or down (−) at rest (°)"),
            ("splay", "turned sideways at rest (°)"),
            ("axis", "what the joint turns around: pitch = up and down, yaw = sideways, roll = a twist"),
        ],
    ),
    (
        "Its movement",
        "the oscillator (CPG) that swings the joint",
        &[
            ("amplitude", "how far the joint swings (°)"),
            ("offset", "the middle of the swing (°)"),
            ("phase", "when in the beat it swings (°)"),
            ("mirror", "also build its copy on the other side: a pair"),
            ("mirror_phase", "the copy swings this much later (°)"),
        ],
    ),
];

impl Design {
    pub fn new() -> Self {
        Self {
            path: None,
            text: String::new(),
            saved: String::new(),
            creature: None,
            problems: Vec::new(),
            selected: None,
            jump_to: None,
            last_cursor: None,
            yaw: 0.9,
            pitch: 0.35,
            dist: 2.0,
            note: None,
        }
    }

    pub fn open(&mut self, path: &Path, rules: &Rules) {
        match std::fs::read_to_string(path) {
            Ok(t) => {
                self.text = t.replace("\r\n", "\n");
                self.saved = self.text.clone();
                self.path = Some(path.to_path_buf());
                self.selected = None;
                self.creature = None;
                self.note = None;
                self.read(rules);
                // Far enough to see it all.
                if let Some(c) = &self.creature {
                    let parts = c.parts();
                    let pose = rest_pose(&parts);
                    let (mut lo, mut hi) = (Vector::splat(f32::INFINITY), Vector::splat(f32::NEG_INFINITY));
                    for (p, (at, _)) in parts.iter().zip(&pose) {
                        let r = p.half[0].max(p.half[1]).max(p.half[2]) as f32;
                        lo = lo.min(*at - Vector::splat(r));
                        hi = hi.max(*at + Vector::splat(r));
                    }
                    self.dist = (0.2 + 1.15 * (hi - lo).length()).clamp(0.5, 8.0);
                }
            }
            Err(e) => self.note = Some((false, format!("{}: {e}", path.display()))),
        }
    }

    /// Read the text: the creature it makes, or what is wrong with it.
    fn read(&mut self, rules: &Rules) {
        self.problems.clear();
        match toml::from_str::<Creature3>(&self.text) {
            Ok(c) if c.urdf.is_some() => {
                self.problems.push("this animal's body is a URDF file: open that file in a text editor".to_string());
            }
            Ok(c) if c.segments.is_empty() => self.problems.push("no [[segment]]: segment 0 is the torso".to_string()),
            Ok(c) => {
                if let Err(errs) = c.validate(rules) {
                    self.problems.extend(errs);
                }
                self.creature = Some(c);
            }
            Err(e) => self.problems.push(e.to_string()),
        }
    }

    /// Show segment `k` (and find its lines).
    pub fn select(&mut self, k: Option<usize>) {
        self.selected = k;
        if let Some(r) = k.and_then(|k| blocks(&self.text).get(k).cloned()) {
            self.jump_to = Some(self.text[..r.start].chars().count());
        }
    }

    pub fn unsaved(&self) -> bool {
        self.text != self.saved
    }

    /// Save to its file, or to `to`; true when saved.
    fn save(&mut self, to: Option<PathBuf>) -> bool {
        let Some(path) = to.or_else(|| self.path.clone()) else { return false };
        match std::fs::write(&path, &self.text) {
            Ok(()) => {
                self.saved = self.text.clone();
                self.note = Some((true, format!("Saved {}", path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()))));
                self.path = Some(path);
                true
            }
            Err(e) => {
                self.note = Some((false, format!("Not saved: {e}")));
                false
            }
        }
    }

    /// The file, editable, the selected segment lit. Returns true when a
    /// file was saved (the folder should be read again).
    pub fn text_panel(&mut self, ui: &mut egui::Ui, folder: &Path, entries: &[Entry3], rules: &Rules) -> bool {
        let mut saved = false;
        ui.heading("The file");
        let files: Vec<&PathBuf> = entries.iter().map(|e| &e.path).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml"))).collect();
        if self.path.is_none() {
            if let Some(p) = entries.iter().find(|e| e.creature.as_ref().is_ok_and(|c| c.robot.is_none())).map(|e| e.path.clone()) {
                self.open(&p, rules);
            }
        }
        let name = |p: &Path| p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let current = self.path.as_deref().map(name).unwrap_or_else(|| "(choose a file)".to_string());
        let mut pick = None;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("design file").selected_text(current).width(190.0).show_ui(ui, |ui| {
                for p in &files {
                    if ui.selectable_label(self.path.as_ref() == Some(*p), name(p)).clicked() {
                        pick = Some((*p).clone());
                    }
                }
            });
            if ui.add_enabled(self.unsaved() && self.path.is_some(), egui::Button::new("💾 Save")).on_hover_text("Write the changes to the file").clicked() {
                saved |= self.save(None);
            }
            if ui.button("Save as…").on_hover_text("Save as a new file: your own animal").clicked() {
                if let Some(to) = rfd::FileDialog::new().set_directory(folder).add_filter("creature", &["toml"]).set_file_name("my-animal.toml").save_file() {
                    saved |= self.save(Some(to));
                }
            }
            if ui.add_enabled(self.unsaved(), egui::Button::new("↺")).on_hover_text("Undo the changes: back to the file").clicked() {
                self.text = self.saved.clone();
                self.read(rules);
            }
        });
        if let Some(p) = pick {
            self.open(&p, rules);
        }
        if self.unsaved() {
            ui.label(RichText::new("Changed: not saved yet").small().color(Color32::from_rgb(230, 170, 60)));
        }
        for p in &self.problems {
            ui.label(RichText::new(format!("⚠ {p}")).small().color(Color32::LIGHT_RED));
        }
        if let Some((good, n)) = &self.note {
            ui.label(RichText::new(n).small().color(if *good { Color32::from_rgb(120, 200, 120) } else { Color32::LIGHT_RED }));
        }
        if self.path.is_none() {
            ui.label("No animal file in this folder.");
            return saved;
        }
        let blocks = blocks(&self.text);
        let lit = self.selected.and_then(|k| blocks.get(k).cloned());
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = highlight(text.as_str(), lit.clone(), ui.visuals());
            job.wrap.max_width = wrap;
            ui.painter().layout_job(job)
        };
        let id = egui::Id::new(TEXT_ID);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let out = egui::TextEdit::multiline(&mut self.text).id(id).code_editor().desired_width(f32::INFINITY).layouter(&mut layouter).show(ui);
            if out.response.response.changed() {
                self.read(rules);
            }
            if let Some(at) = self.jump_to.take() {
                let mut state = out.state.clone();
                state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
                state.store(ui.ctx(), id);
                let r = out.galley.pos_from_cursor(CCursor::new(at)).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect(r.expand2(Vec2::new(0.0, 60.0)), Some(Align::Center));
                self.last_cursor = Some(at);
            } else if let Some(range) = out.cursor_range {
                let at: usize = range.primary.index.into();
                if self.last_cursor != Some(at) {
                    self.last_cursor = Some(at);
                    let byte = self.text.char_indices().nth(at).map_or(self.text.len(), |(b, _)| b);
                    if let Some(k) = blocks.iter().position(|b| b.contains(&byte) || b.end == byte) {
                        self.selected = Some(k);
                    }
                }
            }
        });
        saved
    }

    /// What the selected segment's fields mean.
    pub fn info_panel(&mut self, ui: &mut egui::Ui, rules: &Rules) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let Some(c) = &self.creature else {
                ui.heading("File ↔ shape");
                ui.label("Open an animal file on the left.");
                return;
            };
            let Some(k) = self.selected.filter(|&k| k < c.segments.len()) else {
                ui.heading("File ↔ shape");
                ui.label("Each [[segment]] in the file is one part of the body:");
                ui.label("• its box: how long, high and wide;");
                ui.label("• its joint: which part it hangs off, where, at what angle, and what it turns around;");
                ui.label("• its movement: how its joint swings.");
                ui.add_space(4.0);
                ui.label("Segment 0 is the torso; every other one hangs off an earlier one, so the parts make a tree.");
                ui.add_space(4.0);
                ui.label("Click a part in the picture to find its lines, or put the cursor in a segment to see its part. Change a number: the picture follows. Then Save, and train it in Race.");
                ui.add_space(8.0);
                ui.label(RichText::new("[brain]").monospace().strong());
                ui.label("frequency: beats a second; coupling: how strongly the joints keep in step.");
                if c.fixed {
                    ui.add_space(8.0);
                    ui.label(RichText::new("fixed = true").monospace().strong());
                    ui.label("Segment 0 is fixed to the ground: a robot arm's base.");
                }
                return;
            };
            let s = &c.segments[k];
            let parts = c.parts();
            ui.heading(if k == 0 { "Segment 0: the torso".to_string() } else { format!("Segment {k}") });
            if k == 0 {
                ui.label(if c.fixed { "The base, fixed to the ground (fixed = true). The other parts hang off it, or off each other." } else { "The middle of the body: every other part hangs off it, or off each other." });
            } else {
                let copies = parts.iter().filter(|p| p.segment == k).count();
                ui.label(format!(
                    "Hangs off segment {} (blue in the picture); its joint is the red dot, the red line what it turns around.{}",
                    s.parent,
                    if copies > 1 { format!(" Built {copies} times: with its mirror copies.") } else { String::new() }
                ));
            }
            let depth = if s.depth > 0.0 { s.depth } else { s.width };
            let value = |f: &str| -> String {
                match f {
                    "length" => format!("{}", s.length),
                    "width" => format!("{}", s.width),
                    "depth" => if s.depth > 0.0 { format!("{}", s.depth) } else { format!("0 (= {depth})") },
                    "parent" => format!("{}", s.parent),
                    "attach" => format!("{}", s.attach),
                    "side" => format!("{}", s.side),
                    "angle" => format!("{}", s.angle),
                    "splay" => format!("{}", s.splay),
                    "axis" => format!("{:?}", s.axis).to_lowercase(),
                    "amplitude" => format!("{:.1}", s.amplitude),
                    "offset" => format!("{:.1}", s.offset),
                    "phase" => format!("{:.0}", s.phase),
                    "mirror" => format!("{}", s.mirror),
                    _ => format!("{}", s.mirror_phase),
                }
            };
            for (g, (title, what, fields)) in GROUPS.iter().enumerate() {
                if k == 0 && g > 0 {
                    break;
                }
                ui.add_space(8.0);
                ui.label(RichText::new(*title).strong().size(15.0));
                ui.label(RichText::new(*what).small().weak());
                for (f, meaning) in fields.iter() {
                    if *f == "mirror_phase" && !s.mirror {
                        continue;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{f} = {}", value(f))).monospace().strong());
                        ui.label(RichText::new(*meaning).weak());
                    });
                }
            }
            if k > 0 {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("Every joint turns at most ±{:.0}° from its rest angle, with the same motor (the rules).", rules.joint_range)).small().weak());
            }
        });
    }
    /// The shape at rest: click a part to select its segment.
    pub fn canvas(&mut self, ui: &mut egui::Ui) {
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        let painter = painter.with_clip_rect(rect);
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw += d.x * 0.008;
            self.pitch = (self.pitch + d.y * 0.006).clamp(-0.2, 1.45);
        }
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if resp.hovered() && scroll != 0.0 {
            self.dist = (self.dist * (-scroll * 0.002).exp()).clamp(0.4, 20.0);
        }
        gradient(&painter, rect, Color32::from_rgb(70, 82, 100), Color32::from_rgb(36, 42, 52));
        let Some(c) = &self.creature else {
            painter.text(rect.center(), Align2::CENTER_CENTER, "No shape: open an animal file on the left.", FontId::proportional(18.0), Color32::from_gray(200));
            return;
        };
        let parts = c.parts();
        if parts.is_empty() {
            return;
        }
        let pose = rest_pose(&parts);
        // Standing on the floor: the lowest corner at 0.
        let corners = |k: usize| -> Vec<Vector> {
            let h = parts[k].half.map(|v| v as f32);
            let mut out = Vec::new();
            for i in 0..8 {
                let local = Vector::new(if i & 1 == 0 { -h[0] } else { h[0] }, if i & 2 == 0 { -h[1] } else { h[1] }, if i & 4 == 0 { -h[2] } else { h[2] });
                out.push(pose[k].0 + pose[k].1 * local);
            }
            out
        };
        let all: Vec<Vector> = (0..parts.len()).flat_map(corners).collect();
        let low = all.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let lift = Vector::new(0.0, -low, 0.0);
        let (mut lo, mut hi) = (Vector::splat(f32::INFINITY), Vector::splat(f32::NEG_INFINITY));
        for p in &all {
            lo = lo.min(*p + lift);
            hi = hi.max(*p + lift);
        }
        let cam = Camera::new((lo + hi) / 2.0, self.yaw, self.pitch, self.dist, rect, Rotation::IDENTITY);
        // The floor: a grid every 10 cm.
        let reach = ((hi - lo).length() * 1.2).max(0.6);
        let middle = (lo + hi) / 2.0;
        let n = (reach / 0.1).ceil() as i32;
        for i in -n..=n {
            let a = i as f32 * 0.1;
            let stroke = Stroke::new(if i == 0 { 1.6 } else { 0.8 }, Color32::from_white_alpha(if i == 0 { 70 } else { 28 }));
            for (p, q) in [
                (Vector::new(middle.x + a, 0.0, middle.z - reach), Vector::new(middle.x + a, 0.0, middle.z + reach)),
                (Vector::new(middle.x - reach, 0.0, middle.z + a), Vector::new(middle.x + reach, 0.0, middle.z + a)),
            ] {
                if let Some(s) = cam.segment(p, q) {
                    painter.line_segment(s, stroke);
                }
            }
        }
        let rgb = c.color.unwrap_or([200, 140, 70]);
        let base = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        let light = Vector::new(-0.35, -1.0, -0.25).normalize();
        let parent_seg = self.selected.and_then(|k| (k > 0).then(|| c.segments.get(k).map(|s| s.parent)).flatten());
        // Every face, farthest first; remember which part it is, to click.
        let mut faces: Vec<(f32, Vec<Pos2>, Color32, usize)> = Vec::new();
        let mesh = |p: &Part| Shape3::Cuboid(p.half.map(|v| v as f32)).mesh();
        for (k, p) in parts.iter().enumerate() {
            let m = mesh(p);
            let color = if Some(p.segment) == self.selected {
                Color32::from_rgb(250, 215, 80)
            } else if Some(p.segment) == parent_seg {
                Color32::from_rgb(120, 170, 235)
            } else {
                base
            };
            for f in &m.polygons {
                let world: Vec<Vector> = f.iter().map(|q| pose[k].0 + pose[k].1 * *q + lift).collect();
                let normal = (world[1] - world[0]).cross(world[2] - world[0]).normalize_or_zero();
                let mid = world.iter().copied().sum::<Vector>() / world.len() as f32;
                if normal.dot(cam.eye - mid) <= 0.0 {
                    continue;
                }
                let pts: Option<Vec<Pos2>> = world.iter().map(|&q| cam.project(q).map(|q| q.0)).collect();
                let Some(pts) = pts else { continue };
                let lit = 0.4 + 0.6 * normal.dot(-light).max(0.0);
                faces.push(((mid - cam.eye).dot(cam.fwd), pts, shade(color, lit), k));
            }
        }
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, pts, color, _) in &faces {
            painter.add(Shape::convex_polygon(pts.clone(), *color, Stroke::NONE));
            for i in 0..pts.len() {
                painter.line_segment([pts[i], pts[(i + 1) % pts.len()]], Stroke::new(1.0, shade(*color, 0.55)));
            }
        }
        // The selected part's joint and its axis.
        if let Some(sel) = self.selected {
            for (k, p) in parts.iter().enumerate().filter(|(_, p)| p.segment == sel && p.parent.is_some()) {
                let joint = pose[k].0 - pose[k].1 * Vector::new(p.half[0] as f32, 0.0, 0.0) + lift;
                let axis = pose[k].1 * (axis_frame(p.axis) * Vector::X) * p.sign as f32;
                if let Some(s) = cam.segment(joint - axis * 0.14, joint + axis * 0.14) {
                    painter.line_segment(s, Stroke::new(3.0, Color32::from_rgb(230, 60, 60)));
                    painter.text(s[1] + Vec2::new(4.0, 0.0), Align2::LEFT_CENTER, "axis", FontId::proportional(12.0), Color32::from_rgb(255, 120, 120));
                }
                if let Some((q, _)) = cam.project(joint) {
                    painter.circle(q, 5.0, Color32::from_rgb(230, 60, 60), Stroke::new(1.5, Color32::WHITE));
                }
            }
        }
        // The segment numbers.
        for (k, p) in parts.iter().enumerate() {
            if let Some((q, _)) = cam.project(pose[k].0 + lift) {
                let label = if p.mirrored { format!("{}'", p.segment) } else { format!("{}", p.segment) };
                let galley = painter.layout_no_wrap(label, FontId::proportional(12.0), Color32::WHITE);
                let r = Rect::from_center_size(q, galley.size()).expand2(Vec2::new(4.0, 1.0));
                painter.rect_filled(r, 6.0, Color32::from_black_alpha(160));
                painter.galley(r.min + Vec2::new(4.0, 1.0), galley, Color32::WHITE);
            }
        }
        painter.text(rect.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP, "Click a part · drag to turn · scroll to zoom · grid: 10 cm", FontId::proportional(13.0), Color32::from_gray(200));
        if resp.clicked() {
            if let Some(at) = resp.interact_pointer_pos() {
                let hit = faces.iter().rev().find(|(_, pts, _, _)| inside(pts, at)).map(|f| parts[f.3].segment);
                self.selected = hit;
                if let Some(k) = hit {
                    let b = blocks(&self.text);
                    if let Some(r) = b.get(k) {
                        self.jump_to = Some(self.text[..r.start].chars().count());
                    }
                }
            }
        }
    }
}

/// Where each `[[segment]]` is in the text (bytes): from the comments just
/// above it to its last line.
fn blocks(text: &str) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        lines.push((at, l));
        at += l.len();
    }
    let header = |l: &str| l.trim_start().starts_with('[');
    let mut out = Vec::new();
    for (i, (_, l)) in lines.iter().enumerate() {
        if l.trim() != "[[segment]]" {
            continue;
        }
        let mut first = i;
        while first > 0 && lines[first - 1].1.trim_start().starts_with('#') {
            first -= 1;
        }
        let mut last = i;
        while last + 1 < lines.len() && !header(lines[last + 1].1) {
            last += 1;
        }
        // Not the blank lines and the next one's comments at its end.
        while last > i && (lines[last].1.trim().is_empty() || lines[last].1.trim_start().starts_with('#')) {
            last -= 1;
        }
        out.push(lines[first].0..lines[last].0 + lines[last].1.len());
    }
    out
}

/// The file's text, coloured: comments, headers, and the selected segment lit.
fn highlight(text: &str, lit: Option<Range<usize>>, visuals: &egui::Visuals) -> LayoutJob {
    let dark = visuals.dark_mode;
    let mut job = LayoutJob::default();
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        let t = l.trim_start();
        let color = if t.starts_with('#') {
            if dark { Color32::from_rgb(120, 170, 110) } else { Color32::from_rgb(50, 120, 50) }
        } else if t.starts_with('[') {
            if dark { Color32::from_rgb(110, 170, 240) } else { Color32::from_rgb(25, 85, 190) }
        } else {
            visuals.strong_text_color()
        };
        let on = lit.as_ref().is_some_and(|r| r.start <= at && at < r.end);
        let background = match (on, dark) {
            (false, _) => Color32::TRANSPARENT,
            (true, true) => Color32::from_rgb(85, 72, 25),
            (true, false) => Color32::from_rgb(255, 232, 140),
        };
        job.append(l, 0.0, TextFormat { font_id: FontId::monospace(13.0), color, background, ..Default::default() });
        at += l.len();
    }
    job
}

/// A point inside a convex polygon (either way round).
fn inside(pts: &[Pos2], p: Pos2) -> bool {
    let n = pts.len();
    let mut sign = 0.0f32;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_block_runs_from_its_comments_to_its_last_line() {
        let text = "name = \"x\"\n[brain]\nfrequency = 1.0\n\n# The torso.\n[[segment]]\nlength = 0.5\n\n# A leg,\n# down.\n[[segment]]\nparent = 0\n";
        let b = blocks(text);
        assert_eq!(b.len(), 2);
        assert_eq!(&text[b[0].clone()], "# The torso.\n[[segment]]\nlength = 0.5\n");
        assert_eq!(&text[b[1].clone()], "# A leg,\n# down.\n[[segment]]\nparent = 0\n");
    }

    #[test]
    fn a_point_is_inside_a_square_either_way_round() {
        let sq = [Pos2::new(0.0, 0.0), Pos2::new(1.0, 0.0), Pos2::new(1.0, 1.0), Pos2::new(0.0, 1.0)];
        let back: Vec<Pos2> = sq.iter().rev().copied().collect();
        assert!(inside(&sq, Pos2::new(0.5, 0.5)) && inside(&back, Pos2::new(0.5, 0.5)));
        assert!(!inside(&sq, Pos2::new(1.5, 0.5)));
    }
}
