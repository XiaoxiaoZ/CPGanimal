//! 3D creature files. The format is the 2D one (a 2D creature loads as it is:
//! boxes as deep as they are wide, all joints going up and down), plus four
//! things a body in 3D needs: how deep a box is, where across its parent it is
//! attached, which way its joint turns, and pairs of limbs.
//!
//! A creature can also be a URDF robot: `urdf = "robot.urdf"` instead of
//! segments, and a `[joint.<name>]` table for how each of its joints moves
//! (see urdf.rs). A `.urdf` file on its own loads too, moving by default.
//!
//! Axes: x forward, y up, z to the right.

use crate::plan::Plan;
use crate::urdf::Robot;
use cpg_arena::creature::{Brain, Meta, Rules};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The axis a joint turns around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// Up and down, as every joint in 2D.
    #[default]
    Pitch,
    /// Side to side.
    Yaw,
    /// Twisting around the segment's own length.
    Roll,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Creature3 {
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    /// A URDF robot instead of segments: its file, from this file's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urdf: Option<String>,
    /// A robot arm: the torso (segment 0) is its base, fixed to the ground.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    pub brain: Brain,
    /// Segment 0 is the torso; every other one hangs off an earlier one.
    #[serde(rename = "segment", default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment3>,
    /// For a URDF robot: how each joint moves, by the joint's name (a joint
    /// not here moves by default; see `Robot::brain_of`).
    #[serde(rename = "joint", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub joints: BTreeMap<String, JointBrain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
    /// The URDF robot, read.
    #[serde(skip)]
    pub robot: Option<Arc<Robot>>,
}

/// How a joint of a URDF robot moves: its oscillator's amplitude and offset
/// (deg, or cm for a prismatic joint) and phase (deg).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JointBrain {
    pub amplitude: f64,
    pub offset: f64,
    pub phase: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Segment3 {
    /// The 2D fields: see the 2D guide.
    pub parent: usize,
    pub attach: f64,
    pub angle: f64,
    pub length: f64,
    pub width: f64,
    pub amplitude: f64,
    pub offset: f64,
    pub phase: f64,
    /// Size across (m); 0 means as deep as `width` (a 2D creature's boxes).
    pub depth: f64,
    /// Where across the parent it is attached: −1 its left side, 0 the
    /// middle, 1 its right side.
    pub side: f64,
    /// Turned sideways at rest (deg): 90 points it to the right.
    pub splay: f64,
    /// The axis its joint turns around.
    pub axis: Axis,
    /// Also build a mirror copy on the other side (children included), its
    /// oscillation `mirror_phase` degrees later: a pair of legs.
    pub mirror: bool,
    pub mirror_phase: f64,
}

impl Default for Segment3 {
    fn default() -> Self {
        Self {
            parent: 0,
            attach: 0.0,
            angle: 0.0,
            length: 0.0,
            width: 0.0,
            amplitude: 0.0,
            offset: 0.0,
            phase: 0.0,
            depth: 0.0,
            side: 0.0,
            splay: 0.0,
            axis: Axis::Pitch,
            mirror: false,
            mirror_phase: 180.0,
        }
    }
}

/// One box of a built creature, mirror copies included.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The segment of the file it comes from (its genes).
    pub segment: usize,
    /// The part it hangs off (None for the torso).
    pub parent: Option<usize>,
    /// Half its length, height and depth (m).
    pub half: [f64; 3],
    /// Where the joint is, on the parent (in the parent's frame).
    pub anchor: [f64; 3],
    /// Rest angles (deg): pitch, then splay.
    pub angle: f64,
    pub splay: f64,
    pub axis: Axis,
    /// −1 on a mirror copy whose joint turns sideways or twists, so that the
    /// copy moves as a mirror image.
    pub sign: f64,
    /// Added to the segment's phase (deg): 0, or `mirror_phase` for a copy.
    pub phase_shift: f64,
    /// A mirror copy (or hangs off one).
    pub mirrored: bool,
}

impl Creature3 {
    /// A creature file (`.toml`), or a URDF file on its own (`.urdf`).
    pub fn load(path: &Path) -> Result<Self, String> {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("urdf")) {
            return Self::from_urdf(path);
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut c: Creature3 = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(file) = &c.urdf {
            if !c.segments.is_empty() {
                return Err(format!("{}: a creature has segments or a urdf, not both", path.display()));
            }
            let urdf = path.parent().unwrap_or(Path::new(".")).join(file);
            c.robot = Some(Arc::new(crate::urdf::load(&urdf)?));
        }
        Ok(c)
    }

    /// A URDF robot as a creature, every joint moving by default.
    pub fn from_urdf(path: &Path) -> Result<Self, String> {
        let robot = crate::urdf::load(path)?;
        Ok(Creature3 {
            name: robot.name.clone(),
            author: String::new(),
            color: None,
            urdf: path.file_name().map(|n| n.to_string_lossy().into_owned()),
            fixed: false,
            brain: Brain { frequency: 1.0, coupling: 4.0 },
            segments: Vec::new(),
            joints: BTreeMap::new(),
            meta: None,
            robot: Some(Arc::new(robot)),
        })
    }

    /// Save as a creature file; a URDF robot's file is named from where this
    /// one is (relative, so the two can move together; absolute on another drive).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut c = self.clone();
        if let Some(robot) = &self.robot {
            let here = std::path::absolute(path).ok().and_then(|p| p.parent().map(Path::to_path_buf));
            c.urdf = Some(here.and_then(|h| relative(&h, &robot.path)).unwrap_or_else(|| robot.path.display().to_string()));
        }
        let text = toml::to_string_pretty(&c).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// What the physics builds.
    pub fn plan(&self, rules: &Rules) -> Plan {
        match &self.robot {
            Some(robot) => robot.plan(&self.name, self.brain.frequency, self.brain.coupling, &self.joints, rules),
            None => crate::plan::from_segments(self, rules),
        }
    }

    /// How many bodies it is built of (boxes, or the robot's links merged by fixed joints).
    pub fn body_count(&self) -> usize {
        self.robot.as_ref().map_or_else(|| self.parts().len(), |r| r.bodies.len())
    }

    fn depth(s: &Segment3) -> f64 {
        if s.depth > 0.0 { s.depth } else { s.width }
    }

    /// The boxes to build, mirror copies expanded: a mirrored segment gets a
    /// copy on the other side, and the children of each copy follow it.
    pub fn parts(&self) -> Vec<Part> {
        let mut parts: Vec<Part> = Vec::new();
        // The parts each segment became.
        let mut built: Vec<Vec<usize>> = Vec::new();
        for (i, s) in self.segments.iter().enumerate() {
            let half = [s.length / 2.0, s.width / 2.0, Self::depth(s) / 2.0];
            if i == 0 {
                built.push(vec![0]);
                let p = Part { segment: 0, parent: None, half, anchor: [0.0; 3], angle: 0.0, splay: 0.0, axis: Axis::Pitch, sign: 1.0, phase_shift: 0.0, mirrored: false };
                parts.push(p);
                continue;
            }
            let mut mine = Vec::new();
            for &pi in built[s.parent.min(i - 1)].clone().iter() {
                let parent = parts[pi].clone();
                let make = |mirrored: bool, shift: f64| {
                    let flip = if mirrored { -1.0 } else { 1.0 };
                    Part {
                        segment: i,
                        parent: Some(pi),
                        half,
                        anchor: [s.attach * parent.half[0], 0.0, flip * s.side * parent.half[2]],
                        angle: s.angle,
                        splay: flip * s.splay,
                        axis: s.axis,
                        sign: if mirrored && s.axis != Axis::Pitch { -1.0 } else { 1.0 },
                        phase_shift: shift,
                        mirrored,
                    }
                };
                mine.push(parts.len());
                parts.push(make(parent.mirrored, parent.phase_shift));
                // A pair: the copy on the other side (once, not again for a copy's copy).
                if s.mirror && !parent.mirrored {
                    mine.push(parts.len());
                    parts.push(make(true, parent.phase_shift + s.mirror_phase));
                }
            }
            built.push(mine);
        }
        parts
    }

    /// For each part: is it part of a leg, that is of a pair of limbs (a
    /// mirrored segment, or one hanging off it)? Only legs may touch the
    /// ground in an upright race.
    pub fn legs(&self) -> Vec<bool> {
        let mut on_pair = vec![false; self.segments.len()];
        for (i, s) in self.segments.iter().enumerate() {
            on_pair[i] = i > 0 && (s.mirror || on_pair[s.parent.min(i - 1)]);
        }
        self.parts().iter().map(|p| on_pair[p.segment]).collect()
    }

    /// Which joints' oscillators are coupled, as pairs of joint numbers (joint
    /// k moves part k + 1): each joint with the joint above it on the same
    /// limb, with its mirror twin, and with the next joint on the same parent
    /// (for example the front and the back leg on the torso). Every pair
    /// keeps the phase difference written in the file, so a pair of legs
    /// stays `mirror_phase` apart and the legs stay in step with each other.
    pub fn couplings(parts: &[Part]) -> Vec<(usize, usize)> {
        let joint = |part: usize| part - 1;
        let mut pairs = Vec::new();
        let mut last_on: Vec<Option<usize>> = vec![None; parts.len()];
        for (i, p) in parts.iter().enumerate().skip(1) {
            let parent = p.parent.unwrap_or(0);
            if parent > 0 {
                pairs.push((joint(parent), joint(i)));
            }
            if let Some(prev) = last_on[parent] {
                pairs.push((joint(prev), joint(i)));
            }
            last_on[parent] = Some(i);
            // The twin: the same segment, on the other side.
            if p.mirrored {
                if let Some(twin) = (1..i).find(|&k| parts[k].segment == p.segment && !parts[k].mirrored && is_twin(parts, k, i)) {
                    pairs.push((joint(twin), joint(i)));
                }
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        pairs
    }

    /// What breaks the 3D rules (the 2D rules' limits, a volume budget instead
    /// of an area). A URDF robot is what its file says (its sizes, masses and
    /// motors are its own): only how its joints move is checked.
    pub fn validate(&self, rules: &Rules) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        let within = |v: f64, r: [f64; 2]| v.is_finite() && v >= r[0] - 1e-9 && v <= r[1] + 1e-9;
        if let Some(robot) = &self.robot {
            if !within(self.brain.frequency, rules.frequency) {
                errs.push(format!("frequency {} outside {:?}", self.brain.frequency, rules.frequency));
            }
            for (name, b) in &self.joints {
                let Some(j) = robot.joints.iter().find(|j| &j.name == name) else {
                    errs.push(format!("[joint.{name}]: the robot has no joint '{name}'"));
                    continue;
                };
                let (amp, off) = joint_ranges(j.kind, rules);
                if !within(b.amplitude, amp) || !within(b.offset, off) {
                    errs.push(format!("[joint.{name}]: amplitude {} or offset {} outside {amp:?} and {off:?}", b.amplitude, b.offset));
                }
            }
            if robot.bodies.len() > MAX_ROBOT_BODIES {
                errs.push(format!("{} bodies, at most {MAX_ROBOT_BODIES}", robot.bodies.len()));
            }
            return if errs.is_empty() { Ok(()) } else { Err(errs) };
        }
        if self.segments.is_empty() {
            errs.push("needs at least one [[segment]]".into());
        }
        let parts = self.parts();
        if parts.len() > MAX_PARTS {
            errs.push(format!("{} boxes with the mirror copies, at most {MAX_PARTS}", parts.len()));
        }
        for (i, s) in self.segments.iter().enumerate() {
            if i > 0 && s.parent >= i {
                errs.push(format!("segment {i}: parent {} must come before it", s.parent));
            }
            for (what, v, r) in [("length", s.length, rules.length), ("width", s.width, rules.width), ("depth", Self::depth(s), rules.width)] {
                if !within(v, r) {
                    errs.push(format!("segment {i}: {what} {v} outside {r:?}"));
                }
            }
            if i > 0 {
                for (what, v, r) in [("amplitude", s.amplitude, rules.amplitude), ("offset", s.offset, rules.offset), ("angle", s.angle, rules.angle)] {
                    if !within(v, r) {
                        errs.push(format!("segment {i}: {what} {v} outside {r:?}"));
                    }
                }
                if !within(s.side, [-1.0, 1.0]) || !within(s.attach, [-1.0, 1.0]) {
                    errs.push(format!("segment {i}: attach and side must be in [-1, 1]"));
                }
            }
        }
        let volume: f64 = parts.iter().map(|p| 8.0 * p.half[0] * p.half[1] * p.half[2]).sum();
        if volume > MAX_VOLUME + 1e-9 {
            errs.push(format!("volume {volume:.4} m³ is over the budget of {MAX_VOLUME} m³"));
        }
        if !within(self.brain.frequency, rules.frequency) {
            errs.push(format!("frequency {} outside {:?}", self.brain.frequency, rules.frequency));
        }
        if errs.is_empty() { Ok(()) } else { Err(errs) }
    }
}

/// Parts `a` (an original) and `b` (a mirror copy) of the same segment are
/// twins when their parents are the same part or twins themselves.
fn is_twin(parts: &[Part], a: usize, b: usize) -> bool {
    match (parts[a].parent, parts[b].parent) {
        (Some(pa), Some(pb)) => pa == pb || (parts[pa].segment == parts[pb].segment && is_twin(parts, pa, pb)),
        _ => false,
    }
}

/// A creature file of a folder: the creature, or what is wrong with it.
pub struct Entry3 {
    pub path: std::path::PathBuf,
    pub creature: Result<Creature3, Vec<String>>,
}

/// Every creature file (`*.toml` but `arena.toml`) of `dir`, and every URDF
/// file no creature file there drives, checked against `rules`, by file name.
pub fn load_folder(dir: &Path, rules: &Rules) -> Vec<Entry3> {
    let files: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let has = |p: &PathBuf, ext: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
    let check = |path: &Path| Creature3::load(path).map_err(|e| vec![e]).and_then(|c| c.validate(rules).map(|_| c));
    let mut entries: Vec<Entry3> = files
        .iter()
        .filter(|p| has(p, "toml") && p.file_name().is_some_and(|n| n != "arena.toml"))
        .map(|path| Entry3 { path: path.clone(), creature: check(path) })
        .collect();
    let driven: Vec<PathBuf> = entries.iter().filter_map(|e| e.creature.as_ref().ok()?.robot.as_ref().map(|r| r.path.clone())).collect();
    for path in files.iter().filter(|p| has(p, "urdf")) {
        if !driven.iter().any(|d| std::path::absolute(path).is_ok_and(|p| &p == d)) {
            entries.push(Entry3 { path: path.clone(), creature: check(path) });
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

/// `to` (a file) as a path from the folder `from`, with `/` (`../robots/dog.urdf`);
/// None when they are on different drives.
fn relative(from: &Path, to: &Path) -> Option<String> {
    use std::path::Component;
    let (a, b): (Vec<Component>, Vec<Component>) = (from.components().collect(), to.components().collect());
    if a.first() != b.first() {
        return None;
    }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".to_string(); a.len() - same];
    parts.extend(b[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    Some(parts.join("/"))
}

/// The amplitude and offset a joint of a URDF robot may have: deg, or cm for a prismatic joint.
pub fn joint_ranges(kind: crate::plan::JointKind, rules: &Rules) -> ([f64; 2], [f64; 2]) {
    match kind {
        crate::plan::JointKind::Revolute => (rules.amplitude, rules.offset),
        crate::plan::JointKind::Prismatic => ([0.0, 10.0], [-10.0, 10.0]),
    }
}

/// At most this many bodies in a URDF robot (links joined by fixed joints are one).
pub const MAX_ROBOT_BODIES: usize = 64;

/// At most this many boxes, mirror copies included.
pub const MAX_PARTS: usize = 16;
/// The body budget in 3D (m³): bigger bodies are heavier, not stronger.
pub const MAX_VOLUME: f64 = 0.03;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_need_not_be_symmetric() {
        let rules = crate::sim3::rules3d();
        let load = |n: &str| Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d").join(n)).unwrap();
        // Nothing mirrored: every segment built once, on the side it says.
        let tripod = load("tripod.toml");
        assert!(tripod.validate(&rules).is_ok());
        let parts = tripod.parts();
        assert_eq!(parts.len(), tripod.segments.len());
        assert!(parts[1].anchor[2] > 0.0 && parts[2].anchor[2] > 0.0 && parts[3].anchor[2] < 0.0, "two legs on the right, one on the left");
        // Both: two claws once each, two pairs of legs.
        let crab = load("fiddler-crab.toml");
        assert!(crab.validate(&rules).is_ok());
        assert_eq!(crab.parts().len(), 7);
        // Trained, both walk.
        for n in ["tripod-race.toml", "fiddler-crab-race.toml"] {
            let d = crate::sim3::run_race(&load(n), &rules, crate::sim3::Start::EXACT);
            assert!(d > 8.0, "{n}: {d}");
        }
    }

    fn arena_file(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
    }

    #[test]
    fn a_2d_creature_loads_as_it_is() {
        let c = Creature3::load(&arena_file("../arena/creatures/walker.toml")).unwrap();
        let parts = c.parts();
        assert_eq!(parts.len(), c.segments.len());
        assert!(parts.iter().all(|p| p.axis == Axis::Pitch && p.anchor[2] == 0.0 && !p.mirrored));
        // As deep as wide.
        assert!(parts.iter().zip(&c.segments).all(|(p, s)| (p.half[2] * 2.0 - s.width).abs() < 1e-12));
        assert!(c.validate(&Rules::default()).is_ok(), "{:?}", c.validate(&Rules::default()));
    }

    #[test]
    fn a_robot_file_finds_its_urdf_from_anywhere_and_a_folder_lists_bare_urdfs() {
        assert_eq!(relative(Path::new("C:/a/b"), Path::new("C:/a/c/d.urdf")).as_deref(), Some("../c/d.urdf"));
        assert_eq!(relative(Path::new("C:/a"), Path::new("C:/a/d.urdf")).as_deref(), Some("d.urdf"));
        let dir = std::env::temp_dir().join("arena3d-robot-files");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("brains")).unwrap();
        let urdf = dir.join("robot-dog.urdf");
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d/robot-dog.urdf"), &urdf).unwrap();
        let rules = Rules::default();
        // A bare URDF is a creature of its own.
        let folder = load_folder(&dir, &rules);
        assert_eq!(folder.len(), 1);
        let mut c = folder[0].creature.clone().unwrap();
        // Saved in another folder, it names the URDF relative to it, and loads back.
        c.joints.insert("front_left_hip".into(), JointBrain { amplitude: 20.0, offset: 5.0, phase: 30.0 });
        let file = dir.join("brains").join("dog.toml");
        c.save(&file).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("urdf = \"../robot-dog.urdf\""));
        let back = Creature3::load(&file).unwrap();
        assert_eq!(back.joints, c.joints);
        assert_eq!(back.body_count(), 9);
        // Next to the URDF, the creature file drives it: the bare URDF is not listed again.
        c.save(&dir.join("dog.toml")).unwrap();
        let folder = load_folder(&dir, &rules);
        assert_eq!(folder.len(), 1, "{:?}", folder.iter().map(|e| &e.path).collect::<Vec<_>>());
        assert!(folder[0].path.ends_with("dog.toml"));
        // A joint the robot does not have is an error.
        c.joints.insert("tail".into(), JointBrain::default());
        assert!(c.validate(&rules).unwrap_err()[0].contains("tail"));
    }

    #[test]
    fn a_mirrored_leg_is_a_pair_and_its_children_follow() {
        let c = Creature3::load(&arena_file("creatures3d/dog.toml")).unwrap();
        let parts = c.parts();
        // Torso, then four legs of two boxes each.
        assert_eq!(parts.len(), 1 + 4 * 2);
        for k in 1..parts.len() {
            let p = &parts[k];
            let parent = p.parent.unwrap();
            // A lower leg hangs off the upper leg on its own side.
            assert_eq!(parts[parent].mirrored && parent != 0, p.mirrored && parent != 0, "part {k}");
        }
        let (left, right): (Vec<&Part>, Vec<&Part>) = parts[1..].iter().filter(|p| p.parent == Some(0)).partition(|p| !p.mirrored);
        assert_eq!((left.len(), right.len()), (2, 2));
        for (l, r) in left.iter().zip(&right) {
            assert_eq!(l.anchor[2], -r.anchor[2]);
            assert_eq!(r.phase_shift - l.phase_shift, c.segments[l.segment].mirror_phase);
        }
        assert!(c.validate(&Rules::default()).is_ok(), "{:?}", c.validate(&Rules::default()));
    }
}
