//! A body plan: what the physics builds. Both kinds of creature become one: a
//! creature file of segments (every box a body) and a URDF robot (every link
//! a body, links joined by fixed joints merged into one).
//!
//! Axes: x forward, y up, z to the right (a URDF's z up is turned to y up).

use crate::creature3::{Axis, Creature3, Part};
use cpg_arena::cpg::OscParams;
use cpg_arena::creature::Rules;
use rapier3d::prelude::{Pose, Rotation, Vector};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Hard cap on how far a joint of a segment may bend from rest (deg).
pub const MAX_JOINT: f64 = 170.0;

/// The shape of a collider, around its own frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape3 {
    /// Half extents.
    Cuboid([f32; 3]),
    /// Along y, `2 half_height` long (a URDF cylinder, along its z, is turned to y).
    Cylinder { half_height: f32, radius: f32 },
    Ball(f32),
    /// A convex hull (of a mesh): its points and outward triangles.
    Hull { points: Vec<Vector>, triangles: Vec<[u32; 3]> },
}

impl Shape3 {
    pub fn volume(&self) -> f32 {
        match self {
            Shape3::Cuboid(h) => 8.0 * h[0] * h[1] * h[2],
            Shape3::Cylinder { half_height, radius } => PI * radius * radius * 2.0 * half_height,
            Shape3::Ball(r) => 4.0 / 3.0 * PI * r * r * r,
            Shape3::Hull { points, triangles } => {
                // Tetrahedra from the middle (inside: the hull is convex) to every face.
                let o = points.iter().copied().sum::<Vector>() / points.len().max(1) as f32;
                triangles.iter().map(|t| ((points[t[0] as usize] - o).dot((points[t[1] as usize] - o).cross(points[t[2] as usize] - o)) / 6.0).abs()).sum()
            }
        }
    }

    /// The faces to draw (outward), and the points to find the lowest of.
    pub fn mesh(&self) -> Mesh3 {
        let polygons: Vec<Vec<Vector>> = match self {
            Shape3::Cuboid(h) => {
                let corner = |i: usize| Vector::new(if i & 1 == 0 { -h[0] } else { h[0] }, if i & 2 == 0 { -h[1] } else { h[1] }, if i & 4 == 0 { -h[2] } else { h[2] });
                let mut faces = Vec::new();
                for axis in 0..3 {
                    let (bit, u, v) = (1 << axis, 1 << ((axis + 1) % 3), 1 << ((axis + 2) % 3));
                    for side in [0, bit] {
                        faces.push([0, u, u | v, v].iter().map(|&k| corner(k | side)).collect());
                    }
                }
                faces
            }
            Shape3::Cylinder { half_height, radius } => {
                let n = 16;
                let ring = |y: f32| -> Vec<Vector> { (0..n).map(|k| { let a = TAU * k as f32 / n as f32; Vector::new(radius * a.cos(), y, radius * a.sin()) }).collect() };
                let (top, bottom) = (ring(*half_height), ring(-*half_height));
                let mut faces = vec![top.clone(), bottom.clone()];
                for k in 0..n {
                    let j = (k + 1) % n;
                    faces.push(vec![bottom[k], bottom[j], top[j], top[k]]);
                }
                faces
            }
            Shape3::Ball(r) => {
                let (rings, sides) = (8, 12);
                let at = |i: usize, k: usize| {
                    let (lat, lon) = (PI * i as f32 / rings as f32, TAU * k as f32 / sides as f32);
                    Vector::new(r * lat.sin() * lon.cos(), r * lat.cos(), r * lat.sin() * lon.sin())
                };
                let mut faces = Vec::new();
                for i in 0..rings {
                    for k in 0..sides {
                        let j = (k + 1) % sides;
                        let mut f = vec![at(i, k), at(i, j), at(i + 1, j), at(i + 1, k)];
                        f.dedup_by(|a, b| (*a - *b).length() < 1e-6);
                        if (f[0] - f[f.len() - 1]).length() < 1e-6 {
                            f.pop();
                        }
                        faces.push(f);
                    }
                }
                faces
            }
            Shape3::Hull { points, triangles } => triangles.iter().map(|t| t.iter().map(|&i| points[i as usize]).collect()).collect(),
        };
        // Every face wound outward: the shapes are convex, so away from their middle.
        let mut points: Vec<Vector> = Vec::new();
        for p in polygons.iter().flatten() {
            if !points.iter().any(|q| (*q - *p).length() < 1e-6) {
                points.push(*p);
            }
        }
        let middle = points.iter().copied().sum::<Vector>() / points.len().max(1) as f32;
        let polygons = polygons
            .into_iter()
            .filter(|f| f.len() >= 3)
            .map(|mut f| {
                let centre = f.iter().copied().sum::<Vector>() / f.len() as f32;
                if (f[1] - f[0]).cross(f[2] - f[0]).dot(centre - middle) < 0.0 {
                    f.reverse();
                }
                f
            })
            .collect();
        Mesh3 { polygons, points, edges: matches!(self, Shape3::Cuboid(_)) }
    }
}

/// A shape ready to draw: its faces (outward), its corners, and whether its edges are worth a line.
#[derive(Clone, Debug)]
pub struct Mesh3 {
    pub polygons: Vec<Vec<Vector>>,
    pub points: Vec<Vector>,
    pub edges: bool,
}

#[derive(Clone, Debug)]
pub struct Collider3 {
    /// Where on its body.
    pub local: Pose,
    pub shape: Shape3,
    /// Its mass (kg); None: from the density of the arena.
    pub mass: Option<f32>,
    /// False for the mass of a link that has no shape: it touches nothing and is not drawn.
    pub solid: bool,
}

#[derive(Clone, Debug)]
pub struct Body3 {
    pub name: String,
    /// Where it is at rest, the creature's own frame.
    pub rest: Pose,
    pub colliders: Vec<Collider3>,
    /// Part of a leg: may touch the ground in an upright race.
    pub leg: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
    /// Turns around an axis (rad).
    Revolute,
    /// Slides along an axis (m).
    Prismatic,
}

#[derive(Clone, Debug)]
pub struct Joint3 {
    pub name: String,
    pub parent: usize,
    pub child: usize,
    /// The joint's frame on each body; its x axis is the axis. At rest they coincide.
    pub frame1: Pose,
    pub frame2: Pose,
    pub kind: JointKind,
    /// How far it may go from rest (rad or m); None: no limit (a continuous joint).
    pub limits: Option<[f32; 2]>,
    /// Its motor.
    pub stiffness: f32,
    pub damping: f32,
    pub max_force: f32,
    /// What its oscillator aims at (rad, or m for a prismatic joint).
    pub osc: OscParams,
    /// −1 makes the joint move the other way (a mirror copy of a sideways or twisting joint).
    pub sign: f64,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub name: String,
    /// Body 0 is the torso (the root).
    pub bodies: Vec<Body3>,
    pub joints: Vec<Joint3>,
    /// Which joints' oscillators are coupled (see `Creature3::couplings`).
    pub couplings: Vec<(usize, usize)>,
    pub frequency: f64,
    pub coupling: f64,
    /// Where along x its middle is at rest, to start there: the centre of
    /// mass (for boxes of one density, of volume, reckoned in f64 as when the
    /// example creatures were trained: they are chaotic enough to notice).
    pub middle_x: f64,
    /// The torso fixed to the ground: a robot arm's base.
    pub fixed: bool,
}

/// The rotation of a part relative to its parent at rest: splay (turning
/// sideways), then pitch.
pub fn rest(p: &Part) -> Rotation {
    Rotation::from_rotation_y(-(p.splay as f32).to_radians()) * Rotation::from_rotation_z((p.angle as f32).to_radians())
}

/// Turns the joint's x axis (the one a revolute joint turns around) onto the part's axis.
pub fn axis_frame(axis: Axis) -> Rotation {
    match axis {
        Axis::Pitch => Rotation::from_rotation_y(-FRAC_PI_2),
        Axis::Yaw => Rotation::from_rotation_z(FRAC_PI_2),
        Axis::Roll => Rotation::IDENTITY,
    }
}

/// Where the parts are at rest (centre, rotation), the torso at the origin.
pub fn rest_pose(parts: &[Part]) -> Vec<(Vector, Rotation)> {
    let mut pose: Vec<(Vector, Rotation)> = Vec::with_capacity(parts.len());
    for p in parts {
        let Some(pi) = p.parent else {
            pose.push((Vector::ZERO, Rotation::IDENTITY));
            continue;
        };
        let (pc, pr) = pose[pi];
        let rot = pr * rest(p);
        let anchor = pc + pr * Vector::new(p.anchor[0] as f32, p.anchor[1] as f32, p.anchor[2] as f32);
        pose.push((anchor + rot * Vector::new(p.half[0] as f32, 0.0, 0.0), rot));
    }
    pose
}

/// Names of the parts as links: the segment's number, `_mirror` for a mirror copy.
pub fn part_names(parts: &[Part]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (k, p) in parts.iter().enumerate() {
        let base = if k == 0 { "body".to_string() } else { format!("segment{}{}", p.segment, if p.mirrored { "_mirror" } else { "" }) };
        let name = if names.contains(&base) { format!("{base}_{k}") } else { base };
        names.push(name);
    }
    names
}

/// The plan of a creature of segments: a box per part, a revolute joint per
/// joint, the same motor for every joint (the rules').
pub fn from_segments(c: &Creature3, rules: &Rules) -> Plan {
    let parts = c.parts();
    let pose = rest_pose(&parts);
    let legs = c.legs();
    let names = part_names(&parts);
    let bodies = parts
        .iter()
        .enumerate()
        .map(|(k, p)| Body3 {
            name: names[k].clone(),
            rest: Pose::from_parts(pose[k].0, pose[k].1),
            colliders: vec![Collider3 { local: Pose::IDENTITY, shape: Shape3::Cuboid(p.half.map(|v| v as f32)), mass: None, solid: true }],
            leg: legs[k],
        })
        .collect();
    let range = rules.joint_range.min(MAX_JOINT).to_radians() as f32;
    let joints = parts
        .iter()
        .enumerate()
        .filter_map(|(k, p)| {
            let parent = p.parent?;
            let s = &c.segments[p.segment];
            let turn = axis_frame(p.axis);
            let anchor1 = Vector::new(p.anchor[0] as f32, p.anchor[1] as f32, p.anchor[2] as f32);
            Some(Joint3 {
                name: format!("joint_{}", names[k]),
                parent,
                child: k,
                frame1: Pose::from_parts(anchor1, rest(p) * turn),
                frame2: Pose::from_parts(Vector::new(-p.half[0] as f32, 0.0, 0.0), turn),
                kind: JointKind::Revolute,
                limits: Some([-range, range]),
                stiffness: rules.motor_stiffness as f32,
                damping: rules.motor_damping as f32,
                max_force: rules.motor_torque as f32,
                osc: OscParams { amplitude: s.amplitude.to_radians(), offset: s.offset.to_radians(), phase: (s.phase + p.phase_shift).to_radians() },
                sign: p.sign,
            })
        })
        .collect();
    let volume = |p: &Part| p.half[0] * p.half[1] * p.half[2];
    let middle_x = parts.iter().zip(&pose).map(|(p, (c, _))| c.x as f64 * volume(p)).sum::<f64>() / parts.iter().map(volume).sum::<f64>();
    Plan { name: c.name.clone(), bodies, joints, couplings: Creature3::couplings(&parts), frequency: c.brain.frequency, coupling: c.brain.coupling, middle_x, fixed: c.fixed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_of_every_shape_faces_out() {
        let shapes = [
            Shape3::Cuboid([0.3, 0.1, 0.2]),
            Shape3::Cylinder { half_height: 0.2, radius: 0.05 },
            Shape3::Ball(0.1),
            Shape3::Hull { points: vec![Vector::ZERO, Vector::X, Vector::Y, Vector::Z], triangles: vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]] },
        ];
        for s in shapes {
            let m = s.mesh();
            let middle = m.points.iter().copied().sum::<Vector>() / m.points.len() as f32;
            for f in &m.polygons {
                let centre = f.iter().copied().sum::<Vector>() / f.len() as f32;
                assert!((f[1] - f[0]).cross(f[2] - f[0]).dot(centre - middle) > 0.0, "{s:?}");
            }
        }
        // Volumes.
        assert!((Shape3::Cuboid([0.5, 0.5, 0.5]).volume() - 1.0).abs() < 1e-6);
        let tetra = Shape3::Hull { points: vec![Vector::ZERO, Vector::X, Vector::Y, Vector::Z], triangles: vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]] };
        assert!((tetra.volume() - 1.0 / 6.0).abs() < 1e-6);
    }
}
