//! 3D physics: creatures of boxes on flat ground, their joints driven by the
//! same CPG as in 2D, coupled along the body (see cpg3). Each creature runs in its own lane and they do not touch.

use crate::cpg3::Cpg3;
use crate::creature3::{Axis, Creature3, Part};
use cpg_arena::cpg::OscParams;
use cpg_arena::creature::Rules;
use cpg_arena::sim::terrain_height;
use rapier3d::parry::utils::Array2;
use rapier3d::prelude::*;
use std::f32::consts::FRAC_PI_2;

/// Density of the boxes (kg/m³): the 2D density (kg/m²) spread over a body 0.1 m deep.
pub const DENSITY: f64 = 100.0;
/// Distance between the lanes of a race (m).
pub const LANE: f64 = 1.6;
/// Hard cap on how far a joint may bend from rest (deg).
const MAX_JOINT: f64 = 170.0;

/// Beyond these (m/s, rad/s) a part is taken for a physics glitch.
const MAX_SPEED: f32 = 10.0;
const MAX_SPIN: f32 = 50.0;
/// The most the whole body can be pushed up by its legs (m/s²): about 6 g;
/// animals take off with 3 to 5 g.
pub const MAX_KICK: f64 = 60.0;

const GROUND: Group = Group::GROUP_1;
const BODY: Group = Group::GROUP_2;

pub struct Racer {
    pub name: String,
    pub bodies: Vec<RigidBodyHandle>,
    /// Which parts are legs (may touch the ground in an upright race).
    pub legs: Vec<bool>,
    pub half: Vec<[f32; 3]>,
    joints: Vec<ImpulseJointHandle>,
    signs: Vec<f64>,
    range: f64,
    cpg: Cpg3,
    pub start: [f64; 3],
}

/// A box ready to draw.
#[derive(Clone, Copy, Debug)]
pub struct BoxView {
    pub racer: usize,
    pub center: [f32; 3],
    /// Rotation as a quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    pub half: [f32; 3],
}

pub struct World3 {
    pub world: PhysicsWorld,
    pub racers: Vec<Racer>,
    pub rules: Rules,
    pub time: f64,
    /// The hills along the track (x, height), the same across every lane; empty when flat.
    pub terrain: Vec<[f32; 2]>,
    ground: Vec<ColliderHandle>,
}

/// Motor stiffness in 3D (N·m/rad). The 2D arena's 40 is enough for bodies
/// lying on the ground, but legs that hold a body up, bent, give way under it.
pub const STIFFNESS_3D: f64 = 150.0;

/// The rules in 3D: the 2D rules with stiffer motors (still the same motor
/// for every joint of every creature).
pub fn rules3d() -> Rules {
    Rules { motor_stiffness: STIFFNESS_3D, ..Rules::default() }
}

/// The rules of a folder: its arena.toml over the 3D rules.
pub fn load_rules(dir: &std::path::Path) -> Result<Rules, String> {
    let file = dir.join("arena.toml");
    let mut rules = Rules::load_dir(dir)?;
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if !text.parse::<toml::Table>().is_ok_and(|t| t.contains_key("motor_stiffness")) {
        rules.motor_stiffness = STIFFNESS_3D;
    }
    Ok(rules)
}

/// The hilly part of a track (m): from behind the start to well past where anyone gets.
const TERRAIN_X: (f64, f64) = (-20.0, 300.0);
const TERRAIN_STEP: f64 = 0.1;

/// Height of a terrain polyline (x, height) at `x` (0 outside it).
pub fn height_at(terrain: &[[f32; 2]], x: f32) -> f32 {
    let i = terrain.partition_point(|p| p[0] < x);
    match (i.checked_sub(1).map(|k| terrain[k]), terrain.get(i)) {
        (Some(a), Some(b)) if b[0] > a[0] => a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]),
        _ => 0.0,
    }
}

/// The rotation of a part relative to its parent at rest: splay (turning
/// sideways), then pitch.
fn rest(p: &Part) -> Rotation {
    Rotation::from_rotation_y(-(p.splay as f32).to_radians()) * Rotation::from_rotation_z((p.angle as f32).to_radians())
}

/// Turns the joint's x axis (the one a revolute joint turns around) onto the part's axis.
fn axis_frame(axis: Axis) -> Rotation {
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

impl World3 {
    /// Every creature in its own lane, side by side. The ground has the hills
    /// of `rules` (as in 2D: the first metre is flat, the same hills in every
    /// lane), and the slope tilts gravity, as in 2D: x stays along the track.
    pub fn race(creatures: &[Creature3], rules: &Rules) -> Self {
        let mut world = PhysicsWorld::new();
        world.integration_parameters.dt = rules.dt as f32;
        let s = rules.slope.to_radians() as f32;
        world.gravity = Vector::new(-9.81 * s.sin(), -9.81 * s.cos(), 0.0);
        let groups = InteractionGroups::new(GROUND, Group::ALL, InteractionTestMode::And);
        let ground = world.bodies.insert(RigidBodyBuilder::fixed().translation(Vector::new(0.0, -0.5, 0.0)));
        let col = ColliderBuilder::cuboid(2000.0, 0.5, 2000.0).friction(rules.friction as f32).collision_groups(groups);
        let mut grounds = vec![world.colliders.insert_with_parent(col, ground, &mut world.bodies)];
        let n = creatures.len() as f64;
        let mut terrain = Vec::new();
        if rules.terrain_roughness > 0.0 {
            let (x0, x1) = TERRAIN_X;
            let cols = ((x1 - x0) / TERRAIN_STEP) as usize + 1;
            terrain = (0..cols).map(|j| {
                let x = x0 + j as f64 * TERRAIN_STEP;
                [x as f32, terrain_height(x, rules.terrain_roughness, rules.terrain_seed) as f32]
            }).collect();
            // Rows run across the track (z), columns along it (x): two rows, the same hills in every lane.
            let heights = Array2::from_fn(2, cols, |_, j| terrain[j][1]);
            let across = (n * LANE + 40.0) as f32;
            let body = world.bodies.insert(RigidBodyBuilder::fixed().translation(Vector::new(((x0 + x1) / 2.0) as f32, 0.0, 0.0)));
            let col = ColliderBuilder::heightfield(heights, Vector::new((x1 - x0) as f32, 1.0, across)).friction(rules.friction as f32).collision_groups(groups);
            grounds.push(world.colliders.insert_with_parent(col, body, &mut world.bodies));
        }
        let mut w = Self { world, racers: Vec::new(), rules: rules.clone(), time: 0.0, terrain, ground: grounds };
        for (k, c) in creatures.iter().enumerate() {
            w.spawn(c, (k as f64 - (n - 1.0) / 2.0) * LANE);
        }
        w
    }

    /// Build a creature with its centre of volume at (0, z), resting just above the ground.
    fn spawn(&mut self, c: &Creature3, z: f64) {
        let rules = &self.rules;
        let parts = c.parts();
        let pose = rest_pose(&parts);
        let volume = |p: &Part| p.half[0] * p.half[1] * p.half[2];
        let total: f64 = parts.iter().map(volume).sum();
        let cx = parts.iter().zip(&pose).map(|(p, (c, _))| c.x as f64 * volume(p)).sum::<f64>() / total;
        let (mut min_y, mut x_range) = (f32::INFINITY, (f32::INFINITY, f32::NEG_INFINITY));
        for (p, (center, rot)) in parts.iter().zip(&pose) {
            for corner in corners(p.half.map(|h| h as f32)) {
                let k = *center + *rot * corner;
                min_y = min_y.min(k.y);
                x_range = (x_range.0.min(k.x), x_range.1.max(k.x));
            }
        }
        // Just above the highest ground under it (a long creature may reach the first hills).
        let (a, b) = (x_range.0 - cx as f32, x_range.1 - cx as f32);
        let base = (0..=20).map(|i| height_at(&self.terrain, a + (b - a) * i as f32 / 20.0)).fold(0.0, f32::max);
        let shift = Vector::new(-cx as f32, 0.02 - min_y + base, z as f32);

        let groups = InteractionGroups::new(BODY, GROUND, InteractionTestMode::And);
        let mut bodies = Vec::new();
        let mut half = Vec::new();
        for (p, (center, rot)) in parts.iter().zip(&pose) {
            let rb = RigidBodyBuilder::dynamic().pose(Pose::from_parts(*center + shift, *rot)).can_sleep(false);
            let h = self.world.bodies.insert(rb);
            let hf = p.half.map(|v| v as f32);
            let col = ColliderBuilder::cuboid(hf[0], hf[1], hf[2]).density(DENSITY as f32).friction(rules.friction as f32).collision_groups(groups);
            self.world.colliders.insert_with_parent(col, h, &mut self.world.bodies);
            bodies.push(h);
            half.push(hf);
        }

        let range = rules.joint_range.min(MAX_JOINT).to_radians();
        let (mut joints, mut signs, mut osc) = (Vec::new(), Vec::new(), Vec::new());
        for (i, p) in parts.iter().enumerate() {
            let Some(pi) = p.parent else { continue };
            let s = &c.segments[p.segment];
            let turn = axis_frame(p.axis);
            let anchor1 = Vector::new(p.anchor[0] as f32, p.anchor[1] as f32, p.anchor[2] as f32);
            let anchor2 = Vector::new(-p.half[0] as f32, 0.0, 0.0);
            let mut j: GenericJoint = RevoluteJointBuilder::new(Vector::X)
                .contacts_enabled(false)
                .limits([-range as f32, range as f32])
                .motor_model(MotorModel::ForceBased)
                .motor_position(0.0, rules.motor_stiffness as f32, rules.motor_damping as f32)
                .motor_max_force(rules.motor_torque as f32)
                .into();
            // At rest the two frames coincide: the child sits at its rest rotation.
            j.set_local_frame1(Pose::from_parts(anchor1, rest(p) * turn));
            j.set_local_frame2(Pose::from_parts(anchor2, turn));
            joints.push(self.world.impulse_joints.insert(bodies[pi], bodies[i], j, true));
            signs.push(p.sign);
            osc.push(OscParams { amplitude: s.amplitude.to_radians(), offset: s.offset.to_radians(), phase: (s.phase + p.phase_shift).to_radians() });
        }
        let start = self.com_of(&bodies);
        self.racers.push(Racer { name: c.name.clone(), bodies, legs: c.legs(), half, joints, signs, range, cpg: Cpg3::new(c.brain.frequency, c.brain.coupling, osc, &Creature3::couplings(&parts)), start });
    }

    /// Advance the CPGs and the physics by one `rules.dt`.
    pub fn step(&mut self) {
        let dt = self.rules.dt;
        for r in &mut self.racers {
            r.cpg.step(dt);
            for (k, &jh) in r.joints.iter().enumerate() {
                let cmd = r.cpg.output(k);
                let target = (r.signs[k] * cmd.angle).clamp(-r.range, r.range);
                if let Some(j) = self.world.impulse_joints.get_mut(jh, false) {
                    j.data.set_motor(JointAxis::AngX, target as f32, (r.signs[k] * cmd.velocity) as f32, self.rules.motor_stiffness as f32, self.rules.motor_damping as f32);
                }
            }
        }
        self.world.step();
        self.time += dt;
    }

    fn com_of(&self, bodies: &[RigidBodyHandle]) -> [f64; 3] {
        let (mut m, mut c) = (0.0, [0.0; 3]);
        for &h in bodies {
            let b = &self.world.bodies[h];
            let p = b.center_of_mass();
            let w = b.mass() as f64;
            m += w;
            c = [c[0] + w * p.x as f64, c[1] + w * p.y as f64, c[2] + w * p.z as f64];
        }
        c.map(|v| v / m)
    }

    /// Centre of mass of racer `k`.
    pub fn com(&self, k: usize) -> [f64; 3] {
        self.com_of(&self.racers[k].bodies)
    }

    /// How far racer `k` went forward (x).
    pub fn progress(&self, k: usize) -> f64 {
        self.com(k)[0] - self.racers[k].start[0]
    }

    /// The physics of racer `k` blew up.
    /// Racer `k` touches the ground with something else than a leg (its
    /// body, tail or head): in an upright race, it has fallen.
    pub fn fallen(&self, k: usize) -> bool {
        let r = &self.racers[k];
        r.bodies.iter().zip(&r.legs).filter(|(_, &leg)| !leg).any(|(h, _)| {
            self.world.bodies[*h].colliders().iter().any(|&c| {
                self.ground.iter().any(|&g| self.world.narrow_phase.contact_pair(c, g).is_some_and(|p| p.has_any_active_contact()))
            })
        })
    }

    /// The physics of racer `k` blew up: a part moving or spinning faster
    /// than motors this size can make it (a real 50 cm jump takes 3 m/s).
    /// Evolution finds such glitches at once, and they would win every task.
    pub fn is_broken(&self, k: usize) -> bool {
        self.com(k).iter().any(|v| !v.is_finite() || v.abs() > 1e4)
            || self.racers[k].bodies.iter().any(|&h| {
                let b = &self.world.bodies[h];
                b.linvel().length() > MAX_SPEED || b.angvel().length() > MAX_SPIN
            })
    }

    pub fn boxes(&self) -> Vec<BoxView> {
        let mut out = Vec::new();
        for (k, r) in self.racers.iter().enumerate() {
            for (h, half) in r.bodies.iter().zip(&r.half) {
                let p = self.world.bodies[*h].position();
                let (t, q) = (p.translation, p.rotation);
                out.push(BoxView { racer: k, center: [t.x, t.y, t.z], rotation: [q.x, q.y, q.z, q.w], half: *half });
            }
        }
        out
    }
}

/// The eight corners of a box of half extents `h`, around its centre.
pub fn corners(h: [f32; 3]) -> [Vector; 8] {
    let mut out = [Vector::ZERO; 8];
    for (i, c) in out.iter_mut().enumerate() {
        let s = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
        *c = Vector::new(s(1) * h[0], s(2) * h[1], s(4) * h[2]);
    }
    out
}

/// An upright race: only the legs may touch the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Upright {
    /// How far it went before it fell (or in the whole race).
    pub distance: f64,
    /// Seconds it stayed up, of the race's `time`.
    pub standing: f64,
    pub time: f64,
    pub fell: bool,
}

impl Upright {
    /// The score: a point for every second standing, the distance in the
    /// share of the race it stood, and 2 off for falling. Standing still for
    /// the whole race beats a dash and a fall, and walking upright beats both.
    pub fn score(&self) -> f64 {
        self.standing + self.distance * self.standing / self.time - if self.fell { 2.0 } else { 0.0 }
    }
}

/// Race on two (or more) legs: the race ends when anything but a leg touches the ground.
pub fn run_upright(c: &Creature3, rules: &Rules) -> Upright {
    let mut w = World3::race(std::slice::from_ref(c), rules);
    let steps = (rules.race_time / rules.dt).round() as usize;
    let time = rules.race_time;
    for _ in 0..steps {
        w.step();
        if w.is_broken(0) {
            return Upright { distance: -100.0, standing: 0.0, time, fell: true };
        }
        if w.fallen(0) {
            return Upright { distance: w.progress(0), standing: w.time, time, fell: true };
        }
    }
    Upright { distance: w.progress(0), standing: w.time, time, fell: false }
}

/// Seconds between pushes when standing, and how hard a push is: the speed it
/// would give the whole creature (m/s).
pub const PUSH_EVERY: f64 = 2.0;
pub const PUSH_SPEED: f64 = 0.4;

impl World3 {
    /// Push racer `k`'s body (part 0) so that the whole creature would move at
    /// `speed` (m/s) in `direction` (x, z): a shove of the same strength for
    /// a light and a heavy creature.
    pub fn push(&mut self, k: usize, direction: [f64; 2], speed: f64) {
        let mass: f32 = self.racers[k].bodies.iter().map(|&h| self.world.bodies[h].mass()).sum();
        let d = Vector::new(direction[0] as f32, 0.0, direction[1] as f32).normalize_or_zero();
        let body = self.racers[k].bodies[0];
        self.world.bodies[body].apply_impulse(d * mass * speed as f32, true);
    }
}

impl World3 {
    /// How high the lowest point of racer `k` is above the ground (m): above 0, the whole creature is in the air.
    pub fn clearance(&self, k: usize) -> f64 {
        let r = &self.racers[k];
        let mut lowest = f32::INFINITY;
        for (h, half) in r.bodies.iter().zip(&r.half) {
            let p = self.world.bodies[*h].position();
            for c in corners(*half) {
                let q = p.translation + p.rotation * c;
                lowest = lowest.min(q.y - height_at(&self.terrain, q.x));
            }
        }
        lowest as f64
    }

    /// Which way racer `k`'s body points, around the vertical (rad): 0 along
    /// the track, growing as it turns left.
    pub fn heading(&self, k: usize) -> f64 {
        let f = *self.world.bodies[self.racers[k].bodies[0]].rotation() * Vector::X;
        (-f.z).atan2(f.x) as f64
    }

    /// How fast racer `k`'s centre of mass goes up (m/s).
    pub fn rising(&self, k: usize) -> f64 {
        let (mut m, mut p) = (0.0, 0.0);
        for &h in &self.racers[k].bodies {
            let b = &self.world.bodies[h];
            m += b.mass() as f64;
            p += (b.mass() * b.linvel().y) as f64;
        }
        p / m
    }
}

/// The highest jump in `rules.race_time` (m): the most the lowest point of
/// the creature got above the ground, so the whole of it was in the air (the
/// first second, while it settles, does not count). −1 if its physics break,
/// or if the whole body is thrown up harder than legs can (`MAX_KICK`): a
/// glitch of the physics, which evolution finds at once.
pub fn run_jump(c: &Creature3, rules: &Rules) -> f64 {
    let mut w = World3::race(std::slice::from_ref(c), rules);
    let steps = (rules.race_time / rules.dt).round() as usize;
    let mut best: f64 = 0.0;
    let mut rise = w.rising(0);
    for _ in 0..steps {
        w.step();
        let now = w.rising(0);
        if w.is_broken(0) || now - rise > MAX_KICK * rules.dt {
            return -1.0;
        }
        rise = now;
        if w.time > 1.0 {
            best = best.max(w.clearance(0));
        }
    }
    best
}

/// How far a creature turns around on its legs in `rules.race_time` (deg,
/// positive to the left), counting whole turns: as in an upright race, it
/// ends when anything but a leg touches the ground (no spinning like a top on
/// its back). 0 if its physics break.
pub fn run_turn(c: &Creature3, rules: &Rules) -> f64 {
    let mut w = World3::race(std::slice::from_ref(c), rules);
    let steps = (rules.race_time / rules.dt).round() as usize;
    let (mut last, mut total) = (w.heading(0), 0.0);
    for _ in 0..steps {
        w.step();
        if w.is_broken(0) {
            return 0.0;
        }
        if w.fallen(0) {
            break;
        }
        let h = w.heading(0);
        // The change since the last step, the short way round.
        total += (h - last + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        last = h;
    }
    total.to_degrees()
}

/// The pushes of a standing test: every `PUSH_EVERY` seconds, from a turning
/// direction (front, side, back, other side, and between).
pub fn push_direction(n: usize) -> [f64; 2] {
    let a = n as f64 * 3.0 * std::f64::consts::FRAC_PI_4;
    [a.cos(), a.sin()]
}

/// Stand on the legs for `rules.race_time` while being pushed every few
/// seconds; `distance` is how far it got pushed (or walked) from its start.
pub fn run_stand(c: &Creature3, rules: &Rules) -> Upright {
    let mut w = World3::race(std::slice::from_ref(c), rules);
    let steps = (rules.race_time / rules.dt).round() as usize;
    let every = (PUSH_EVERY / rules.dt).round() as usize;
    let time = rules.race_time;
    let drift = |w: &World3| {
        let (c, s) = (w.com(0), w.racers[0].start);
        ((c[0] - s[0]).powi(2) + (c[2] - s[2]).powi(2)).sqrt()
    };
    for step in 1..=steps {
        if step % every == 0 {
            w.push(0, push_direction(step / every - 1), PUSH_SPEED);
        }
        w.step();
        if w.is_broken(0) {
            return Upright { distance: 100.0, standing: 0.0, time, fell: true };
        }
        if w.fallen(0) {
            return Upright { distance: drift(&w), standing: w.time, time, fell: true };
        }
    }
    Upright { distance: drift(&w), standing: w.time, time, fell: false }
}

/// Distance a creature goes forward in `rules.race_time` (−100 when its physics break).
pub fn run_race(c: &Creature3, rules: &Rules) -> f64 {
    let mut w = World3::race(std::slice::from_ref(c), rules);
    let steps = (rules.race_time / rules.dt).round() as usize;
    for _ in 0..steps {
        w.step();
        if w.is_broken(0) {
            return -100.0;
        }
    }
    w.progress(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load(name: &str) -> Creature3 {
        Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
    }

    #[test]
    fn a_creature_stands_on_the_ground_and_its_pairs_are_mirror_images() {
        let c = load("creatures3d/dog.toml");
        let w = World3::race(std::slice::from_ref(&c), &Rules::default());
        let boxes = w.boxes();
        let lowest = boxes
            .iter()
            .flat_map(|b| {
                let q = Rotation::from_xyzw(b.rotation[0], b.rotation[1], b.rotation[2], b.rotation[3]);
                corners(b.half).map(|k| (Vector::from(b.center) + q * k).y)
            })
            .fold(f32::INFINITY, f32::min);
        assert!((lowest - 0.02).abs() < 1e-4, "lowest corner at {lowest}");
        // Each mirror copy is the reflection of its original across the creature's middle.
        let parts = c.parts();
        let z0 = boxes[0].center[2];
        for (i, p) in parts.iter().enumerate().filter(|(_, p)| p.mirrored) {
            let twin = parts.iter().position(|q| !q.mirrored && q.segment == p.segment).unwrap();
            let (a, b) = (boxes[i].center, boxes[twin].center);
            assert!((a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5 && ((a[2] - z0) + (b[2] - z0)).abs() < 1e-5, "part {i}: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn a_creature_walks_on_the_hills_not_through_them() {
        // The hill dog was trained on environments 100 to 102.
        let rules = crate::environment::environment(&rules3d(), 100);
        let mut w = World3::race(&[load("creatures3d/hill-dog.toml")], &rules);
        assert!(w.terrain.iter().any(|p| p[1] > 0.05));
        let mut highest_ground = 0.0f32;
        for step in 0..900 {
            w.step();
            if step % 30 == 0 {
                for b in w.boxes() {
                    let q = Rotation::from_xyzw(b.rotation[0], b.rotation[1], b.rotation[2], b.rotation[3]);
                    for k in corners(b.half) {
                        let p = Vector::from(b.center) + q * k;
                        let ground = height_at(&w.terrain, p.x);
                        highest_ground = highest_ground.max(ground);
                        assert!(p.y > ground - 0.03, "t {:.1}: corner at {p:?}, ground {ground}", w.time);
                    }
                }
            }
        }
        // It got onto the hills.
        assert!(highest_ground > 0.05, "{highest_ground}");
    }

    #[test]
    fn only_legs_may_touch_the_ground_in_an_upright_race() {
        let rules = rules3d();
        // The untrained T. rex falls on its face; the trotter goes on its four legs the whole race.
        let rex = run_upright(&load("creatures3d/trex.toml"), &rules);
        assert!(rex.fell && rex.standing < 5.0, "{rex:?}");
        let trotter = run_upright(&load("creatures3d/trotter.toml"), &rules);
        assert!(!trotter.fell && trotter.distance > 5.0, "{trotter:?}");
        // The trained one stays on its two legs, and walks.
        let walker = run_upright(&load("creatures3d/rex.toml"), &rules);
        assert!(!walker.fell && walker.distance > 5.0, "{walker:?}");
        // A worm has no legs: it is down from the start.
        assert!(run_upright(&load("creatures3d/worm.toml"), &rules).fell);
    }

    #[test]
    fn pushes_move_a_creature_that_does_not_hold_its_ground() {
        let rules = rules3d();
        // The pushes are real: the trotter is shoved (and walks) far from where it stood...
        let trotter = run_stand(&load("creatures3d/trotter.toml"), &rules);
        assert!(trotter.distance > 1.0, "{trotter:?}");
        // ...while the stander, evolved for it, stays up and in place.
        let stander = run_stand(&load("creatures3d/stander.toml"), &rules);
        assert!(!stander.fell && stander.distance < 0.2, "{stander:?}");
        // The pushes turn around: front, side, back, other side, and between.
        let dirs: Vec<[f64; 2]> = (0..8).map(push_direction).collect();
        let sum = dirs.iter().fold([0.0, 0.0], |s, d| [s[0] + d[0], s[1] + d[1]]);
        assert!(sum[0].abs() < 1e-9 && sum[1].abs() < 1e-9);
    }

    #[test]
    fn a_jump_needs_the_whole_body_off_the_ground_and_legs_for_its_push() {
        let rules = rules3d();
        // Lying on the ground is no jump; the jumper gets its whole body well off it.
        assert!(run_jump(&load("creatures3d/worm.toml"), &rules) < 0.01);
        let h = run_jump(&load("creatures3d/jumper.toml"), &rules);
        assert!(h > 0.2 && h < 1.0, "{h}");
        // Thrown up harder than legs can: a glitch, not a jump.
        let mut w = World3::race(&[load("creatures3d/dog.toml")], &rules);
        w.step();
        let before = w.rising(0);
        let body = w.racers[0].bodies[0];
        w.world.bodies[body].apply_impulse(Vector::new(0.0, 50.0, 0.0), true);
        w.step();
        assert!(w.rising(0) - before > MAX_KICK * rules.dt);
    }

    #[test]
    fn turning_counts_whole_turns_on_the_legs() {
        let rules = rules3d();
        let spinner = run_turn(&load("creatures3d/spinner.toml"), &rules);
        assert!(spinner.abs() > 720.0, "{spinner}");
        // A creature with no legs is down from the start: it does not turn.
        assert_eq!(run_turn(&load("creatures3d/worm.toml"), &rules), 0.0);
    }

    #[test]
    fn a_race_is_the_same_every_time_and_stays_sane() {
        let rules = Rules { race_time: 5.0, ..Rules::default() };
        for name in ["creatures3d/dog.toml", "../arena/creatures/worm.toml"] {
            let c = load(name);
            let a = run_race(&c, &rules);
            assert!(a.is_finite() && a > -5.0 && a < 50.0, "{name}: {a}");
            assert_eq!(a, run_race(&c, &rules), "{name}");
        }
    }
}
