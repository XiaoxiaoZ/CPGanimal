//! URDF robots (the Unified Robot Description Format of ROS), both ways.
//!
//! Import: every link becomes a body (links joined by a fixed joint are
//! merged into one), every revolute, continuous or prismatic joint a joint
//! driven by an oscillator. Shapes: box, cylinder, sphere, and meshes (STL or
//! OBJ) as their convex hull; the collision geometry, else the visual one.
//! Masses from `<inertial>`, limits and efforts from `<limit>`. A `world`
//! link the robot is fixed to is left out: here every robot is free.
//!
//! Pairs: two joints whose positions are mirror images across the robot's
//! middle (y ↔ −y in the root link's frame), on the same body or on a pair,
//! are a pair of limbs: their oscillators are coupled, and what hangs off
//! them is a leg.
//!
//! Export: a creature of segments as a URDF, one link per box (mirror copies
//! included) and one joint per joint, so that importing it gives back the
//! same creature.
//!
//! URDF axes are x forward, y left, z up; here y is up and z right.

use crate::creature3::{Creature3, JointBrain};
use crate::plan::{axis_frame, part_names, Body3, Collider3, Joint3, JointKind, Plan, Shape3, MAX_JOINT};
use crate::sim3::DENSITY;
use cpg_arena::cpg::OscParams;
use cpg_arena::creature::Rules;
use rapier3d::prelude::{Pose, Rotation, Vector};
use std::collections::BTreeMap;
use std::f32::consts::FRAC_PI_2;
use std::path::{Path, PathBuf};

/// A joint's oscillator when the creature file does not say: deg, or cm for a prismatic joint.
pub const DEFAULT_AMPLITUDE: f64 = 15.0;
pub const DEFAULT_SLIDE: f64 = 2.0;

/// Two positions closer than this (m) are the same, for finding mirror pairs.
const MIRROR_TOLERANCE: f32 = 2e-3;

/// A URDF frame (z up) turned to the arena's (y up).
pub fn urdf_to_arena() -> Rotation {
    Rotation::from_rotation_x(-FRAC_PI_2)
}

#[derive(Debug, Clone)]
pub struct RobotBody {
    /// Its first link, and every link merged into it.
    pub links: Vec<String>,
    /// Where it is at rest, in the root link's frame (URDF axes).
    pub rest: Pose,
    pub colliders: Vec<Collider3>,
    pub leg: bool,
}

#[derive(Debug, Clone)]
pub struct RobotJoint {
    pub name: String,
    pub parent: usize,
    pub child: usize,
    pub frame1: Pose,
    pub frame2: Pose,
    pub kind: JointKind,
    pub limits: Option<[f32; 2]>,
    /// Its `<limit effort>` (N·m or N), if any.
    pub effort: Option<f32>,
    /// For the second joint of a pair: the first. For the first: the second.
    pub twin_of: Option<usize>,
    pub twin: Option<usize>,
    /// +1 when the pair's axes are mirror images (the same command moves them
    /// as mirror images), −1 when the second one turns the other way.
    pub mirror_sign: f64,
}

#[derive(Debug, Clone)]
pub struct Robot {
    pub name: String,
    /// The URDF file.
    pub path: PathBuf,
    pub bodies: Vec<RobotBody>,
    pub joints: Vec<RobotJoint>,
    pub couplings: Vec<(usize, usize)>,
    /// What was left out or approximated.
    pub notes: Vec<String>,
    /// Fixed to the world (an arm): its root stays put.
    pub fixed: bool,
}

struct Geom {
    local: Pose,
    shape: Shape3,
}

struct Link {
    name: String,
    mass: Option<f32>,
    mass_at: Vector,
    geoms: Vec<Geom>,
}

struct RawJoint {
    name: String,
    kind: String,
    parent: usize,
    child: usize,
    origin: Pose,
    axis: Vector,
    limits: Option<[f32; 2]>,
    effort: Option<f32>,
}

fn floats(s: &str, n: usize, what: &str) -> Result<Vec<f32>, String> {
    let v: Vec<f32> = s.split_whitespace().map(|t| t.parse::<f32>().map_err(|_| format!("{what}: '{s}' is not {n} numbers"))).collect::<Result<_, _>>()?;
    if v.len() != n {
        return Err(format!("{what}: '{s}' is not {n} numbers"));
    }
    Ok(v)
}

fn attr_f32(node: roxmltree::Node, name: &str, what: &str) -> Result<Option<f32>, String> {
    node.attribute(name).map(|s| s.trim().parse::<f32>().map_err(|_| format!("{what}: {name}='{s}' is not a number"))).transpose()
}

/// A URDF `<origin xyz rpy>` (rpy: roll about x, pitch about y, yaw about z, applied in that order).
fn origin(node: Option<roxmltree::Node>, what: &str) -> Result<Pose, String> {
    let Some(node) = node else { return Ok(Pose::IDENTITY) };
    let xyz = node.attribute("xyz").map(|s| floats(s, 3, what)).transpose()?.unwrap_or(vec![0.0; 3]);
    let rpy = node.attribute("rpy").map(|s| floats(s, 3, what)).transpose()?.unwrap_or(vec![0.0; 3]);
    let rot = Rotation::from_rotation_z(rpy[2]) * Rotation::from_rotation_y(rpy[1]) * Rotation::from_rotation_x(rpy[0]);
    Ok(Pose::from_parts(Vector::new(xyz[0], xyz[1], xyz[2]), rot))
}

/// Roll, pitch and yaw of a rotation (the inverse of [`origin`]'s), in f64:
/// near a pitch of ±90° the f32 ones would be off by a milliradian.
#[cfg(test)]
fn rpy(r: Rotation) -> [f64; 3] {
    let (qx, qy, qz, qw) = (r.x as f64, r.y as f64, r.z as f64, r.w as f64);
    let n = (qx * qx + qy * qy + qz * qz + qw * qw).sqrt();
    let (qx, qy, qz, qw) = (qx / n, qy / n, qz / n, qw / n);
    // The columns of the rotation: where x, y and z go.
    let x = [1.0 - 2.0 * (qy * qy + qz * qz), 2.0 * (qx * qy + qw * qz), 2.0 * (qx * qz - qw * qy)];
    let y = [2.0 * (qx * qy - qw * qz), 1.0 - 2.0 * (qx * qx + qz * qz), 2.0 * (qy * qz + qw * qx)];
    let z = [2.0 * (qx * qz + qw * qy), 2.0 * (qy * qz - qw * qx), 1.0 - 2.0 * (qx * qx + qy * qy)];
    let flat = x[0].hypot(x[1]);
    let pitch = (-x[2]).atan2(flat);
    if flat < 1e-9 {
        // Straight up or down: roll and yaw are the same turn.
        return [0.0, pitch, (-y[0]).atan2(y[1])];
    }
    [y[2].atan2(z[2]), pitch, x[1].atan2(x[0])]
}

fn child<'a, 'i>(node: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    node.children().find(|c| c.has_tag_name(tag))
}

/// Where a mesh file is: `package://pkg/path` looks for a folder `pkg` next
/// to the URDF or above it; `file://` and plain paths are from the URDF's folder.
fn mesh_path(file: &str, dir: &Path) -> Option<PathBuf> {
    if let Some(rest) = file.strip_prefix("package://") {
        let (pkg, inner) = rest.split_once('/')?;
        let mut d = Some(dir);
        while let Some(here) = d {
            for candidate in [here.join(pkg).join(inner), if here.file_name().is_some_and(|n| n == pkg) { here.join(inner) } else { PathBuf::new() }] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            d = here.parent();
        }
        // The package's folder may be the URDF's own folder's parent, under another name.
        [dir.join(inner), dir.join("..").join(inner)].into_iter().find(|p| p.is_file())
    } else {
        let p = file.strip_prefix("file://").unwrap_or(file);
        let p = if Path::new(p).is_absolute() { PathBuf::from(p) } else { dir.join(p) };
        p.is_file().then_some(p)
    }
}

/// The vertices of an STL (binary or text) or OBJ file.
fn mesh_points(path: &Path) -> Result<Vec<Vector>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let mut points = Vec::new();
    match ext.as_str() {
        "stl" => {
            let n = bytes.get(80..84).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).unwrap_or(0);
            if bytes.len() == 84 + 50 * n && n > 0 {
                for t in 0..n {
                    for v in 0..3 {
                        let at = 84 + 50 * t + 12 + 12 * v;
                        let f = |k: usize| f32::from_le_bytes([bytes[at + 4 * k], bytes[at + 4 * k + 1], bytes[at + 4 * k + 2], bytes[at + 4 * k + 3]]);
                        points.push(Vector::new(f(0), f(1), f(2)));
                    }
                }
            } else {
                for line in String::from_utf8_lossy(&bytes).lines() {
                    if let Some(rest) = line.trim().strip_prefix("vertex") {
                        points.push(Vector::from_slice(&floats(rest, 3, &path.display().to_string())?));
                    }
                }
            }
        }
        "obj" => {
            for line in String::from_utf8_lossy(&bytes).lines() {
                if let Some(rest) = line.trim().strip_prefix("v ") {
                    let v: Vec<f32> = rest.split_whitespace().take(3).filter_map(|t| t.parse().ok()).collect();
                    if v.len() == 3 {
                        points.push(Vector::from_slice(&v));
                    }
                }
            }
        }
        _ => return Err(format!("{}: only STL and OBJ meshes can be read (or use a box, cylinder or sphere)", path.display())),
    }
    if points.len() < 4 {
        return Err(format!("{}: no shape in it", path.display()));
    }
    Ok(points)
}

/// The shape of a `<geometry>`, around the frame of its `<origin>`.
fn geometry(g: roxmltree::Node, dir: &Path, what: &str) -> Result<(Shape3, Pose), String> {
    let shape = g.children().find(|c| c.is_element()).ok_or_else(|| format!("{what}: empty <geometry>"))?;
    let need = |name: &str| attr_f32(shape, name, what).and_then(|v| v.ok_or_else(|| format!("{what}: <{}> without {name}", shape.tag_name().name())));
    match shape.tag_name().name() {
        "box" => {
            let s = floats(shape.attribute("size").unwrap_or(""), 3, what)?;
            Ok((Shape3::Cuboid([s[0] / 2.0, s[1] / 2.0, s[2] / 2.0]), Pose::IDENTITY))
        }
        // Along z in a URDF, along y here.
        "cylinder" => Ok((Shape3::Cylinder { half_height: need("length")? / 2.0, radius: need("radius")? }, Pose::from_parts(Vector::ZERO, Rotation::from_rotation_x(FRAC_PI_2)))),
        "sphere" => Ok((Shape3::Ball(need("radius")?), Pose::IDENTITY)),
        "mesh" => {
            let file = shape.attribute("filename").ok_or_else(|| format!("{what}: <mesh> without filename"))?;
            let path = mesh_path(file, dir).ok_or_else(|| format!("{what}: mesh '{file}' not found"))?;
            let scale = shape.attribute("scale").map(|s| floats(s, 3, what)).transpose()?.unwrap_or(vec![1.0; 3]);
            let points: Vec<Vector> = mesh_points(&path)?.into_iter().map(|p| p * Vector::from_slice(&scale)).collect();
            let (points, triangles) = rapier3d::parry::transformation::convex_hull(&points);
            if triangles.is_empty() {
                return Err(format!("{what}: mesh '{file}' is flat"));
            }
            Ok((Shape3::Hull { points, triangles }, Pose::IDENTITY))
        }
        other => Err(format!("{what}: unknown shape <{other}>")),
    }
}

fn link(node: roxmltree::Node, dir: &Path) -> Result<Link, String> {
    let name = node.attribute("name").ok_or("a <link> without a name")?.to_string();
    let what = format!("link '{name}'");
    let inertial = child(node, "inertial");
    let mass = inertial.and_then(|i| child(i, "mass")).map(|m| attr_f32(m, "value", &what)).transpose()?.flatten().filter(|m| *m > 0.0);
    let mass_at = origin(inertial.and_then(|i| child(i, "origin")), &what)?.translation;
    // The collision shapes, else the visual ones.
    let mut geoms = Vec::new();
    for tag in ["collision", "visual"] {
        for c in node.children().filter(|c| c.has_tag_name(tag)) {
            let Some(g) = child(c, "geometry") else { continue };
            let (shape, turn) = geometry(g, dir, &what)?;
            geoms.push(Geom { local: origin(child(c, "origin"), &what)? * turn, shape });
        }
        if !geoms.is_empty() {
            break;
        }
    }
    Ok(Link { name, mass, mass_at, geoms })
}

/// The mirror image of a pseudovector (an axis) across the robot's middle (y ↔ −y).
fn mirror_axis(a: Vector) -> Vector {
    Vector::new(-a.x, a.y, -a.z)
}

/// Read a URDF file.
pub fn load(path: &Path) -> Result<Robot, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc = roxmltree::Document::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let root_el = doc.root_element();
    if !root_el.has_tag_name("robot") {
        return Err(format!("{}: not a URDF (no <robot>)", path.display()));
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut notes = Vec::new();
    let links: Vec<Link> = root_el.children().filter(|c| c.has_tag_name("link")).map(|l| link(l, dir)).collect::<Result<_, _>>()?;
    if links.is_empty() {
        return Err(format!("{}: no <link>", path.display()));
    }
    let index = |name: &str| links.iter().position(|l| l.name == name);
    for (i, l) in links.iter().enumerate() {
        if links[..i].iter().any(|o| o.name == l.name) {
            return Err(format!("two links named '{}'", l.name));
        }
    }
    let mut raw = Vec::new();
    for j in root_el.children().filter(|c| c.has_tag_name("joint")) {
        let name = j.attribute("name").ok_or("a <joint> without a name")?.to_string();
        let what = format!("joint '{name}'");
        let end = |tag: &str| -> Result<usize, String> {
            let l = child(j, tag).and_then(|n| n.attribute("link")).ok_or_else(|| format!("{what}: no <{tag} link>"))?;
            index(l).ok_or_else(|| format!("{what}: no link '{l}'"))
        };
        let axis = child(j, "axis").and_then(|a| a.attribute("xyz")).map(|s| floats(s, 3, &what)).transpose()?.map_or(Vector::X, |v| Vector::from_slice(&v));
        let limit = child(j, "limit");
        let (lower, upper) = (limit.map(|l| attr_f32(l, "lower", &what)).transpose()?.flatten(), limit.map(|l| attr_f32(l, "upper", &what)).transpose()?.flatten());
        raw.push(RawJoint {
            kind: j.attribute("type").unwrap_or("fixed").to_string(),
            parent: end("parent")?,
            child: end("child")?,
            origin: origin(child(j, "origin"), &what)?,
            axis: axis.normalize_or_zero(),
            limits: match (lower, upper) {
                (Some(a), Some(b)) if b > a => Some([a, b]),
                _ => None,
            },
            effort: limit.map(|l| attr_f32(l, "effort", &what)).transpose()?.flatten().filter(|e| *e > 0.0),
            name,
        });
    }
    // The root: the link that is no joint's child. A `world` the robot is fixed to is left out.
    let roots: Vec<usize> = (0..links.len()).filter(|&l| !raw.iter().any(|j| j.child == l)).collect();
    let &[mut root] = roots.as_slice() else {
        return Err(format!("{}: {} links are no joint's child, there must be one (the root)", path.display(), roots.len()));
    };
    let mut fixed = false;
    if links[root].name == "world" && links[root].geoms.is_empty() {
        let from: Vec<usize> = (0..raw.len()).filter(|&j| raw[j].parent == root).collect();
        if let &[j] = from.as_slice() {
            fixed = raw[j].kind == "fixed";
            notes.push(if fixed {
                format!("the joint '{}' fixes it to the world: its base stays put (an arm)", raw[j].name)
            } else {
                format!("left out the link 'world' and the joint '{}': here the robot is free", raw[j].name)
            });
            root = raw[j].child;
            raw.remove(j);
        }
    }

    // Place the joints in the file's order, each once its parent is placed.
    let mut body_of: Vec<Option<usize>> = vec![None; links.len()];
    let mut in_body = vec![Pose::IDENTITY; links.len()];
    body_of[root] = Some(0);
    let mut bodies = vec![RobotBody { links: vec![links[root].name.clone()], rest: Pose::IDENTITY, colliders: Vec::new(), leg: false }];
    let mut joints: Vec<RobotJoint> = Vec::new();
    let mut pending: Vec<&RawJoint> = raw.iter().collect();
    while !pending.is_empty() {
        let before = pending.len();
        let mut later = Vec::new();
        for j in pending {
            let Some(pb) = body_of[j.parent] else {
                later.push(j);
                continue;
            };
            if body_of[j.child].is_some() {
                return Err(format!("joint '{}': link '{}' already has a parent", j.name, links[j.child].name));
            }
            match j.kind.as_str() {
                "fixed" => {
                    body_of[j.child] = Some(pb);
                    in_body[j.child] = in_body[j.parent] * j.origin;
                    bodies[pb].links.push(links[j.child].name.clone());
                }
                "revolute" | "continuous" | "prismatic" => {
                    if j.axis == Vector::ZERO {
                        return Err(format!("joint '{}': its axis is 0 0 0", j.name));
                    }
                    // The joint's frame: its x along the axis, turned the shortest way
                    // in y-up axes, as a segment's joint frame is (the solver holds
                    // the other two axes in this frame's directions).
                    let up = urdf_to_arena();
                    let turn = Pose::from_parts(Vector::ZERO, up.inverse() * Rotation::from_rotation_arc(Vector::X, up * j.axis));
                    let at = in_body[j.parent] * j.origin;
                    let b = bodies.len();
                    bodies.push(RobotBody { links: vec![links[j.child].name.clone()], rest: bodies[pb].rest * at, colliders: Vec::new(), leg: false });
                    body_of[j.child] = Some(b);
                    let kind = if j.kind == "prismatic" { JointKind::Prismatic } else { JointKind::Revolute };
                    let limits = if j.kind == "continuous" { None } else { j.limits };
                    joints.push(RobotJoint {
                        name: j.name.clone(),
                        parent: pb,
                        child: b,
                        frame1: at * turn,
                        frame2: turn,
                        kind,
                        limits,
                        effort: j.effort,
                        twin_of: None,
                        twin: None,
                        mirror_sign: 1.0,
                    });
                }
                other => return Err(format!("joint '{}': a {other} joint is not supported (revolute, continuous, prismatic or fixed)", j.name)),
            }
        }
        if later.len() == before {
            let names: Vec<&str> = later.iter().map(|j| j.name.as_str()).collect();
            return Err(format!("joints not connected to the root '{}': {}", links[root].name, names.join(", ")));
        }
        pending = later;
    }
    for (l, link) in links.iter().enumerate() {
        let Some(b) = body_of[l] else {
            notes.push(format!("left out the link '{}': no joint connects it", link.name));
            continue;
        };
        // The link's mass over its shapes by their volume; a mass without a shape is carried by a small ball.
        let volume: f32 = link.geoms.iter().map(|g| g.shape.volume()).sum();
        for g in &link.geoms {
            let mass = link.mass.map(|m| if volume > 0.0 { m * g.shape.volume() / volume } else { m / link.geoms.len() as f32 });
            bodies[b].colliders.push(Collider3 { local: in_body[l] * g.local, shape: g.shape.clone(), mass, solid: true });
        }
        if let (Some(m), true) = (link.mass, link.geoms.is_empty()) {
            bodies[b].colliders.push(Collider3 { local: in_body[l] * Pose::from_translation(link.mass_at), shape: Shape3::Ball(0.03), mass: Some(m), solid: false });
        }
    }
    for b in &mut bodies {
        if b.colliders.is_empty() {
            b.colliders.push(Collider3 { local: Pose::IDENTITY, shape: Shape3::Ball(0.02), mass: Some(0.01), solid: false });
        }
    }

    // Pairs: joints at mirror-image places, on one body or on a pair.
    let mut twin_body = vec![None; bodies.len()];
    for j in 0..joints.len() {
        let at = bodies[joints[j].parent].rest * joints[j].frame1;
        for k in 0..j {
            let other = bodies[joints[k].parent].rest * joints[k].frame1;
            let same_parent = joints[j].parent == joints[k].parent || twin_body[joints[k].parent] == Some(joints[j].parent);
            let (p, q) = (at.translation, other.translation);
            let mirrored = (p.x - q.x).abs() < MIRROR_TOLERANCE && (p.z - q.z).abs() < MIRROR_TOLERANCE && (p.y + q.y).abs() < MIRROR_TOLERANCE && q.y.abs() > MIRROR_TOLERANCE;
            if same_parent && mirrored && joints[k].twin.is_none() && joints[k].twin_of.is_none() && joints[j].kind == joints[k].kind {
                let (a, b) = (other.rotation * Vector::X, at.rotation * Vector::X);
                joints[j].mirror_sign = if b.dot(mirror_axis(a)) >= 0.0 { 1.0 } else { -1.0 };
                joints[j].twin_of = Some(k);
                joints[k].twin = Some(j);
                twin_body[joints[j].child] = Some(joints[k].child);
                twin_body[joints[k].child] = Some(joints[j].child);
                break;
            }
        }
    }
    // Legs: what hangs off a pair.
    for j in &joints {
        if j.twin.is_some() || j.twin_of.is_some() || bodies[j.parent].leg {
            bodies[j.child].leg = true;
        }
    }
    // Couplings: the joint above on the limb, the next joint on the same body, the twin.
    let mut couplings = Vec::new();
    let made = |b: usize| joints.iter().position(|j| j.child == b);
    let mut last_on: Vec<Option<usize>> = vec![None; bodies.len()];
    for (k, j) in joints.iter().enumerate() {
        if let Some(above) = made(j.parent) {
            couplings.push((above, k));
        }
        if let Some(prev) = last_on[j.parent] {
            couplings.push((prev, k));
        }
        last_on[j.parent] = Some(k);
        if let Some(t) = j.twin_of {
            couplings.push((t, k));
        }
    }
    couplings.sort_unstable();
    couplings.dedup();
    let name = root_el.attribute("name").unwrap_or("robot").to_string();
    Ok(Robot { name, path: std::path::absolute(path).unwrap_or(path.to_path_buf()), bodies, joints, couplings, notes, fixed })
}

impl Robot {
    /// How joint `j` moves: what the table says, or the default (a pair's
    /// second joint: as the first, mirrored, half a cycle later).
    pub fn brain_of(&self, j: usize, table: &BTreeMap<String, JointBrain>) -> JointBrain {
        if let Some(b) = table.get(&self.joints[j].name) {
            return *b;
        }
        if let Some(t) = self.joints[j].twin_of {
            let first = self.brain_of(t, table);
            return JointBrain { amplitude: first.amplitude, offset: self.joints[j].mirror_sign * first.offset, phase: first.phase + 180.0 };
        }
        let amplitude = if self.joints[j].kind == JointKind::Prismatic { DEFAULT_SLIDE } else { DEFAULT_AMPLITUDE };
        JointBrain { amplitude, offset: 0.0, phase: 0.0 }
    }

    /// The plan to build: the robot turned y up, its joints driven as `table`
    /// says. Motors: the rules', made as much stronger as a joint's effort is
    /// above the rules' torque.
    pub fn plan(&self, name: &str, frequency: f64, coupling: f64, table: &BTreeMap<String, JointBrain>, rules: &Rules) -> Plan {
        let up = Pose::from_parts(Vector::ZERO, urdf_to_arena());
        // Each body's frame on its first shape rather than at its joint: the
        // same physics, and a box link is then built exactly as a box segment.
        let base: Vec<Pose> = self.bodies.iter().map(|b| b.colliders.first().map_or(Pose::IDENTITY, |c| c.local)).collect();
        let bodies: Vec<Body3> = self
            .bodies
            .iter()
            .zip(&base)
            .map(|(b, at)| Body3 {
                name: b.links[0].clone(),
                rest: up * b.rest * *at,
                colliders: b.colliders.iter().map(|c| Collider3 { local: at.inverse() * c.local, ..c.clone() }).collect(),
                leg: b.leg,
            })
            .collect();
        let joints = self
            .joints
            .iter()
            .enumerate()
            .map(|(k, j)| {
                let brain = self.brain_of(k, table);
                let slide = j.kind == JointKind::Prismatic;
                let to_unit = |v: f64| if slide { v / 100.0 } else { v.to_radians() };
                let strength = (j.effort.unwrap_or(0.0) as f64 / rules.motor_torque).max(1.0);
                let (scale, force) = if slide { (100.0, 20.0) } else { (1.0, 1.0) };
                Joint3 {
                    name: j.name.clone(),
                    parent: j.parent,
                    child: j.child,
                    frame1: base[j.parent].inverse() * j.frame1,
                    frame2: base[j.child].inverse() * j.frame2,
                    kind: j.kind,
                    limits: j.limits,
                    stiffness: (rules.motor_stiffness * strength * scale) as f32,
                    damping: (rules.motor_damping * strength * scale.sqrt()) as f32,
                    max_force: j.effort.unwrap_or((rules.motor_torque * force) as f32),
                    osc: OscParams { amplitude: to_unit(brain.amplitude), offset: to_unit(brain.offset), phase: brain.phase.to_radians() },
                    sign: 1.0,
                }
            })
            .collect();
        let (mut mass, mut moment) = (0.0f64, 0.0f64);
        for b in &bodies {
            for c in &b.colliders {
                let m = c.mass.unwrap_or(DENSITY as f32 * c.shape.volume()) as f64;
                (mass, moment) = (mass + m, moment + m * (b.rest * c.local).translation.x as f64);
            }
        }
        let middle_x = moment / mass.max(1e-12);
        Plan { name: name.to_string(), bodies, joints, couplings: self.couplings.clone(), frequency, coupling, middle_x, fixed: self.fixed }
    }

    /// What was found, in words.
    pub fn describe(&self) -> Vec<String> {
        let mut out = vec![format!("robot '{}': {} bodies, {} joints", self.name, self.bodies.len(), self.joints.len())];
        for (b, body) in self.bodies.iter().enumerate() {
            let mass: f32 = body.colliders.iter().map(|c| c.mass.unwrap_or(DENSITY as f32 * c.shape.volume())).sum();
            let shapes = body.colliders.iter().filter(|c| c.solid).count();
            out.push(format!("  body {b}: {} ({shapes} shapes, {mass:.3} kg){}", body.links.join(" + "), if body.leg { ", leg" } else { "" }));
        }
        for (k, j) in self.joints.iter().enumerate() {
            let limits = j.limits.map_or("no limits".to_string(), |l| if j.kind == JointKind::Prismatic { format!("{:.3}..{:.3} m", l[0], l[1]) } else { format!("{:.0}..{:.0}°", l[0].to_degrees(), l[1].to_degrees()) });
            let pair = match (j.twin_of, j.twin) {
                (Some(t), _) => format!(", pair of '{}'{}", self.joints[t].name, if j.mirror_sign < 0.0 { " (turns the other way)" } else { "" }),
                (_, Some(_)) => ", first of a pair".to_string(),
                _ => String::new(),
            };
            out.push(format!("  joint {k}: {} ({:?}, body {} -> {}, {limits}){pair}", j.name, j.kind, j.parent, j.child));
        }
        out.extend(self.notes.iter().map(|n| format!("  note: {n}")));
        out
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A number for a URDF file: to a micrometre (or microradian), no trailing zeros.
fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

/// A creature of segments as a URDF: a link per box (its mirror copies too),
/// a revolute joint per joint, with the rules' motor as its effort; and how
/// every joint moves, for a creature file that drives the URDF. URDF axes:
/// x forward, y to the left, z up. Each link's frame is at its joint (the
/// torso's at its middle); its box reaches forward along x from there.
pub fn export(c: &Creature3, rules: &Rules) -> Result<(String, BTreeMap<String, JointBrain>), String> {
    if c.robot.is_some() {
        return Err(format!("{} is already a URDF robot", c.name));
    }
    let parts = c.parts();
    let names = part_names(&parts);
    let up = urdf_to_arena();
    // The arena's x, y (up), z (right) as URDF's x, y (left), z (up).
    let urdf = |v: [f64; 3]| [v[0], -v[2], v[1]];
    let range = rules.joint_range.min(MAX_JOINT).to_radians();
    let mut xml = format!("<?xml version=\"1.0\"?>\n<!-- Exported from the CPG Arena 3D: one link per box, one joint per joint. -->\n<robot name=\"{}\">\n", xml_escape(&c.name));
    if c.fixed {
        xml += "  <link name=\"world\"/>\n";
    }
    for (k, p) in parts.iter().enumerate() {
        let [sx, sy, sz] = p.half.map(|h| 2.0 * h);
        let m = DENSITY * sx * sy * sz;
        // The box: length forward, depth across, width up; from the joint (the torso's middle).
        let (bx, bl, bh) = (sx, sz, sy);
        let along = if k == 0 { 0.0 } else { p.half[0] };
        let origin = format!("<origin xyz=\"{} 0 0\" rpy=\"0 0 0\"/>", num(along));
        let size = format!("<box size=\"{} {} {}\"/>", num(bx), num(bl), num(bh));
        xml += &format!(
            "  <link name=\"{}\">\n    <inertial>\n      {origin}\n      <mass value=\"{}\"/>\n      <inertia ixx=\"{}\" ixy=\"0\" ixz=\"0\" iyy=\"{}\" iyz=\"0\" izz=\"{}\"/>\n    </inertial>\n    <visual>\n      {origin}\n      <geometry>{size}</geometry>\n    </visual>\n    <collision>\n      {origin}\n      <geometry>{size}</geometry>\n    </collision>\n  </link>\n",
            names[k],
            num(m),
            num(m / 12.0 * (bl * bl + bh * bh)),
            num(m / 12.0 * (bx * bx + bh * bh)),
            num(m / 12.0 * (bx * bx + bl * bl)),
        );
    }
    if c.fixed {
        // The base standing on the ground.
        xml += &format!("  <joint name=\"fixed_to_world\" type=\"fixed\">\n    <parent link=\"world\"/>\n    <child link=\"{}\"/>\n    <origin xyz=\"0 0 {}\" rpy=\"0 0 0\"/>\n  </joint>\n", names[0], num(parts[0].half[1]));
    }
    let mut table = BTreeMap::new();
    for (k, p) in parts.iter().enumerate() {
        let Some(pi) = p.parent else { continue };
        let s = &c.segments[p.segment];
        // From the parent's joint: to its box's far end... along the attach point; then turned.
        let from = if pi == 0 { 0.0 } else { parts[pi].half[0] };
        let at = urdf([from + p.anchor[0], p.anchor[1], p.anchor[2]]);
        let axis = up.inverse() * (axis_frame(p.axis) * Vector::X) * p.sign as f32;
        let name = format!("joint_{}", names[k]);
        xml += &format!(
            "  <joint name=\"{name}\" type=\"revolute\">\n    <parent link=\"{}\"/>\n    <child link=\"{}\"/>\n    <origin xyz=\"{} {} {}\" rpy=\"0 {} {}\"/>\n    <axis xyz=\"{} {} {}\"/>\n    <limit lower=\"{}\" upper=\"{}\" effort=\"{}\" velocity=\"10\"/>\n  </joint>\n",
            names[pi],
            names[k],
            num(at[0]),
            num(at[1]),
            num(at[2]),
            num(-p.angle.to_radians()),
            num(-p.splay.to_radians()),
            num(axis.x.round() as f64),
            num(axis.y.round() as f64),
            num(axis.z.round() as f64),
            num(-range),
            num(range),
            num(rules.motor_torque),
        );
        table.insert(name, JointBrain { amplitude: s.amplitude, offset: s.offset, phase: s.phase + p.phase_shift });
    }
    xml += "</robot>\n";
    Ok((xml, table))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim3::{rules3d, World3};

    fn file(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
    }

    #[test]
    fn rpy_turns_back_into_the_same_rotation() {
        // Near and at a pitch of ±90° too, where roll and yaw blur.
        for (r, p, y) in [(0.3f32, -0.7f32, 2.1f32), (0.0, 0.0, 0.0), (1.5708, 0.0, 0.0), (-2.0, 1.2, -0.4), (0.3, 1.5703, 0.2), (0.3, FRAC_PI_2, 0.2), (-1.1, -FRAC_PI_2, 0.7)] {
            let q = Rotation::from_rotation_z(y) * Rotation::from_rotation_y(p) * Rotation::from_rotation_x(r);
            let [a, b, c] = rpy(q).map(|v| v as f32);
            let back = Rotation::from_rotation_z(c) * Rotation::from_rotation_y(b) * Rotation::from_rotation_x(a);
            // The angle between them, in radians (from the turn between them: acos of a dot near 1 is too coarse in f32).
            let d = q.inverse() * back;
            let off = 2.0 * (d.x.hypot(d.y).hypot(d.z) as f64).asin();
            assert!(off < 2e-6, "{r} {p} {y} -> {a} {b} {c}: off by {off}");
        }
    }

    #[test]
    fn a_robot_dog_is_read_with_its_pairs_and_legs() {
        let robot = load(&file("creatures3d/robot-dog.urdf")).unwrap();
        // Body (with its head, fixed on), four thighs and four shins (each foot fixed on its shin).
        assert_eq!(robot.bodies.len(), 9, "{:#?}", robot.describe());
        assert_eq!(robot.joints.len(), 8);
        assert!(robot.bodies[0].links.contains(&"head".to_string()));
        // Four pairs: hips and knees, front and back.
        assert_eq!(robot.joints.iter().filter(|j| j.twin_of.is_some()).count(), 4, "{:#?}", robot.describe());
        assert!(!robot.bodies[0].leg && robot.bodies[1..].iter().all(|b| b.leg));
        // The feet are on: a shin and its foot are one body with two shapes.
        assert!(robot.bodies.iter().filter(|b| b.links.len() == 2 && b.links[1].contains("foot")).count() == 4);
        // Masses from the file.
        let total: f32 = robot.bodies.iter().flat_map(|b| &b.colliders).map(|c| c.mass.unwrap()).sum();
        assert!((total - 3.0).abs() < 1e-3, "{total}");
    }

    #[test]
    fn a_creature_exported_and_read_back_moves_the_same() {
        let dir = std::env::temp_dir().join("arena3d-urdf-roundtrip");
        std::fs::create_dir_all(&dir).unwrap();
        let rules = rules3d();
        for name in ["dog", "lizard", "trex"] {
            let c = Creature3::load(&file(&format!("creatures3d/{name}.toml"))).unwrap();
            let (xml, table) = export(&c, &rules).unwrap();
            let urdf = dir.join(format!("{name}.urdf"));
            std::fs::write(&urdf, xml).unwrap();
            let mut back = Creature3::from_urdf(&urdf).unwrap();
            back.brain = c.brain.clone();
            back.joints = table;
            let (a, b) = (c.plan(&rules), back.plan(&rules));
            assert_eq!(a.bodies.len(), b.bodies.len(), "{name}");
            assert_eq!(a.couplings, b.couplings, "{name}");
            assert_eq!(a.bodies.iter().map(|x| x.leg).collect::<Vec<_>>(), b.bodies.iter().map(|x| x.leg).collect::<Vec<_>>(), "{name}");
            // Every box in the same place at rest...
            let wa = World3::race(std::slice::from_ref(&c), &rules);
            let wb = World3::race(std::slice::from_ref(&back), &rules);
            let (pa, pb) = (wa.pieces(), wb.pieces());
            // (the same box: in the URDF it is written length, depth, width
            // in URDF axes, so compare where its corners are).
            for (x, y) in pa.iter().zip(&pb) {
                assert!((x.pose.translation - y.pose.translation).length() < 1e-4, "{name}: {:?} vs {:?}", x.pose, y.pose);
                for p in &x.mesh.points {
                    let q = x.pose.transform_point(*p);
                    assert!(y.mesh.points.iter().any(|r| (y.pose.transform_point(*r) - q).length() < 1e-4), "{name}: corner {q:?}");
                }
            }
            // ...and moving the same way: the dog for a second and a half, the
            // others only through their landing and first steps, for they are
            // chaotic (a 2 µm change to the lizard grows to 20 cm in 2 s, as
            // rounding does here: f32 numbers turned to and from a URDF).
            // Dropped from 30 cm: from the start height (see SPAWN_GAP) the
            // rounding alone decides when a foot's contact starts.
            let (mut wa, mut wb) = (wa, wb);
            for w in [&mut wa, &mut wb] {
                for &h in &w.racers[0].bodies.clone() {
                    let b = &mut w.world.bodies[h];
                    b.set_translation(b.translation() + Vector::new(0.0, 0.3, 0.0), true);
                }
            }
            let steps = if name == "dog" { 90 } else { 40 };
            for _ in 0..steps {
                wa.step();
                wb.step();
                let worst = wa.pieces().iter().zip(wb.pieces()).map(|(x, y)| (x.pose.translation - y.pose.translation).length()).fold(0.0f32, f32::max);
                // A wrong axis, mass or motor is centimetres off in half a second.
                assert!(worst < 5e-3, "{name} at {:.2} s: a box {worst} m off", wa.time);
            }
        }
    }

    #[test]
    fn meshes_world_and_errors() {
        let dir = std::env::temp_dir().join("arena3d-urdf-mesh");
        std::fs::create_dir_all(dir.join("meshes")).unwrap();
        // A binary STL of a tetrahedron, 0.2 m.
        let tri = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| -> Vec<u8> { [[0.0f32; 3], a, b, c].iter().flat_map(|v| v.iter().flat_map(|f| f.to_le_bytes())).chain([0u8, 0]).collect() };
        let (o, x, y, z) = ([0.0, 0.0, 0.0], [0.2, 0.0, 0.0], [0.0, 0.2, 0.0], [0.0, 0.0, 0.2]);
        let mut stl = vec![0u8; 80];
        stl.extend(4u32.to_le_bytes());
        for t in [tri(o, x, y), tri(o, x, z), tri(o, y, z), tri(x, y, z)] {
            stl.extend(t);
        }
        std::fs::write(dir.join("meshes").join("tetra.stl"), stl).unwrap();
        let urdf = r#"<robot name="t">
  <link name="world"/>
  <joint name="fix" type="fixed"><parent link="world"/><child link="base"/></joint>
  <link name="base"><inertial><mass value="1"/></inertial>
    <collision><geometry><mesh filename="package://tpkg/meshes/tetra.stl" scale="1 1 1"/></geometry></collision></link>
  <link name="arm"><collision><origin xyz="0 0 0.1"/><geometry><cylinder radius="0.02" length="0.2"/></geometry></collision></link>
  <joint name="j" type="continuous"><parent link="base"/><child link="arm"/><axis xyz="0 1 0"/></joint>
</robot>"#;
        let path = dir.join("t.urdf");
        std::fs::write(&path, urdf).unwrap();
        // package://tpkg is the URDF's own folder here: found by the fallback.
        let robot = load(&path).unwrap();
        assert_eq!(robot.bodies.len(), 2);
        assert!(robot.notes.iter().any(|n| n.contains("world")));
        assert!(matches!(&robot.bodies[0].colliders[0].shape, Shape3::Hull { points, .. } if points.len() == 4));
        assert_eq!(robot.joints[0].limits, None);
        // A cylinder is turned from z to y.
        let arm = &robot.bodies[1].colliders[0];
        assert!(matches!(arm.shape, Shape3::Cylinder { .. }) && (arm.local.rotation * Vector::Y - Vector::Z).length() < 1e-5);
        // Errors say what is wrong.
        let bad = dir.join("bad.urdf");
        std::fs::write(&bad, r#"<robot name="b"><link name="a"/><link name="b"/><joint name="f" type="floating"><parent link="a"/><child link="b"/></joint></robot>"#).unwrap();
        assert!(load(&bad).unwrap_err().contains("floating"));
        std::fs::write(&bad, r#"<robot name="b"><link name="a"/><link name="b"/></robot>"#).unwrap();
        assert!(load(&bad).unwrap_err().contains("root"));
    }
}
