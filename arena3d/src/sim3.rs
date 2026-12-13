//! 3D physics: creatures on the ground, built from their plan (boxes, or a
//! URDF robot's links), their joints driven by the same CPG as in 2D,
//! coupled along the body (see cpg3). Each creature runs in its own lane and
//! they do not touch.

use crate::cpg3::Cpg3;
use crate::creature3::Creature3;
use crate::plan::{JointKind, Mesh3, Shape3};
use cpg_arena::creature::Rules;
use cpg_arena::sim::terrain_height;
use rapier3d::parry::utils::Array2;
use rapier3d::prelude::*;
use std::sync::Arc;

/// Density of the boxes (kg/m³): the 2D density (kg/m²) spread over a body 0.1 m deep.
pub const DENSITY: f64 = 100.0;
/// Distance between the lanes of a race (m).
pub const LANE: f64 = 1.6;
/// How high above the ground a creature starts (m). It is rapier's prediction
/// distance (0.02 m): whether a foot's contact starts at once or a step later
/// then hangs on rounding, so the same creature as boxes and as a URDF land a
/// little differently. Kept: the trained examples are tuned so finely to
/// this start that 0.1 mm lower makes the trained T. rex fall.
pub const SPAWN_GAP: f32 = 0.02;

/// How a creature starts: moved across the track (m), a little higher (m),
/// turned a little around the vertical (deg). Trained from one exact start, a
/// gait can depend on it to the micrometre (chaos): training from a few starts
/// keeps such gaits from winning.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Start {
    pub lane: f64,
    pub lift: f64,
    pub yaw: f64,
}

impl Start {
    /// Straight, in the middle of the lane, as low as it can start.
    pub const EXACT: Start = Start { lane: 0.0, lift: 0.0, yaw: 0.0 };
}

/// Beyond these (m/s, rad/s) a part is taken for a physics glitch. Light
/// legs swing at up to 11 m/s and 66 rad/s; a glitch throws parts at
/// hundreds of m/s and thousands of rad/s.
const MAX_SPEED: f32 = 25.0;
const MAX_SPIN: f32 = 150.0;
/// Beyond this (m/s) the whole creature is taken for a physics glitch: the
/// fastest gaits move it at 3 m/s, and a 50 cm jump takes 3.1 m/s.
const MAX_BODY_SPEED: f64 = 6.0;
/// The most the whole body can be pushed up by its legs (m/s²): about 6 g;
/// animals take off with 3 to 5 g.
pub const MAX_KICK: f64 = 60.0;

const GROUND: Group = Group::GROUP_1;
const BODY: Group = Group::GROUP_2;

pub struct Racer {
    pub name: String,
    pub bodies: Vec<RigidBodyHandle>,
    /// Which bodies are legs (may touch the ground in an upright race).
    pub legs: Vec<bool>,
    /// What to draw: a shape on a body.
    pub pieces: Vec<Piece>,
    drives: Vec<Drive>,
    cpg: Cpg3,
    pub start: [f64; 3],
    /// Its tip: the far end of its last part (a body, and the point on it).
    pub tip: (RigidBodyHandle, Vector),
    /// Where the tip was at the start: the middle of an arm's drawing.
    pub tip_rest: Vector,
    /// Its torso fixed to the ground (a robot arm).
    pub fixed: bool,
    /// The circles its tip drew so far (turns, either way), and where its
    /// tip was around the circle at the last step.
    pub drawn: f64,
    around: Option<f64>,
}

/// A shape on a body, to draw (and to find the lowest point of).
#[derive(Clone, Debug)]
pub struct Piece {
    pub body: RigidBodyHandle,
    /// Where on the body.
    pub local: Pose,
    pub mesh: Arc<Mesh3>,
}

/// A motor driving one joint from its oscillator.
struct Drive {
    joint: ImpulseJointHandle,
    axis: JointAxis,
    limits: Option<[f32; 2]>,
    sign: f64,
    stiffness: f32,
    damping: f32,
}

/// A piece where it is now, ready to draw.
#[derive(Clone, Debug)]
pub struct PieceView {
    pub racer: usize,
    pub pose: Pose,
    pub mesh: Arc<Mesh3>,
}

pub struct World3 {
    pub world: PhysicsWorld,
    pub racers: Vec<Racer>,
    pub rules: Rules,
    pub time: f64,
    /// The hills along the track (x, height), the same across every lane; empty when flat.
    pub terrain: Vec<[f32; 2]>,
    pub(crate) ground: Vec<ColliderHandle>,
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

impl World3 {
    /// Every creature in its own lane, side by side. The ground has the hills
    /// of `rules` (as in 2D: the first metre is flat, the same hills in every
    /// lane), and the slope tilts gravity, as in 2D: x stays along the track.
    pub fn race(creatures: &[Creature3], rules: &Rules) -> Self {
        let mut w = Self::empty(rules, creatures.len());
        let n = creatures.len() as f64;
        for (k, c) in creatures.iter().enumerate() {
            w.spawn(c, (k as f64 - (n - 1.0) / 2.0) * LANE, Start::EXACT);
        }
        w
    }

    /// The ground of a race of lanes creatures, and no creature yet.
    fn empty(rules: &Rules, lanes: usize) -> Self {
        let mut world = PhysicsWorld::new();
        world.integration_parameters.dt = rules.dt as f32;
        let s = rules.slope.to_radians() as f32;
        world.gravity = Vector::new(-9.81 * s.sin(), -9.81 * s.cos(), 0.0);
        let groups = InteractionGroups::new(GROUND, Group::ALL, InteractionTestMode::And);
        let ground = world.bodies.insert(RigidBodyBuilder::fixed().translation(Vector::new(0.0, -0.5, 0.0)));
        let col = ColliderBuilder::cuboid(2000.0, 0.5, 2000.0).friction(rules.friction as f32).collision_groups(groups);
        let mut grounds = vec![world.colliders.insert_with_parent(col, ground, &mut world.bodies)];
        let n = lanes as f64;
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
        Self { world, racers: Vec::new(), rules: rules.clone(), time: 0.0, terrain, ground: grounds }
    }

    /// One creature alone, starting as `start` says.
    pub fn alone(c: &Creature3, rules: &Rules, start: Start) -> Self {
        let mut w = Self::empty(rules, 1);
        w.spawn(c, 0.0, start);
        w
    }

    /// Build a creature from its plan, its centre of mass at (0, z), resting
    /// just above the ground (moved and turned as `start` says).
    fn spawn(&mut self, c: &Creature3, z: f64, start: Start) {
        let plan = c.plan(&self.rules);
        let rules = &self.rules;
        let meshes: Vec<Vec<Arc<Mesh3>>> = plan.bodies.iter().map(|b| b.colliders.iter().map(|col| Arc::new(col.shape.mesh())).collect()).collect();
        // Its lowest point and its length, at rest.
        let cx = plan.middle_x;
        let (mut min_y, mut x_range) = (f32::INFINITY, (f32::INFINITY, f32::NEG_INFINITY));
        for (b, ms) in plan.bodies.iter().zip(&meshes) {
            for (col, m) in b.colliders.iter().zip(ms) {
                let at = b.rest * col.local;
                if col.solid {
                    for p in &m.points {
                        let k = at.transform_point(*p);
                        min_y = min_y.min(k.y);
                        x_range = (x_range.0.min(k.x), x_range.1.max(k.x));
                    }
                }
            }
        }
        // Just above the highest ground under it (a long creature may reach the first hills).
        let (a, b) = (x_range.0 - cx as f32, x_range.1 - cx as f32);
        let base = (0..=20).map(|i| height_at(&self.terrain, a + (b - a) * i as f32 / 20.0)).fold(0.0, f32::max);
        let shift = if plan.fixed {
            // A fixed base stands on the ground, its middle on the start line.
            let mut torso_min = f32::INFINITY;
            for (col, m) in plan.bodies[0].colliders.iter().zip(&meshes[0]) {
                if col.solid {
                    let at = plan.bodies[0].rest * col.local;
                    torso_min = m.points.iter().map(|p| at.transform_point(*p).y).fold(torso_min, f32::min);
                }
            }
            Vector::new(0.0, height_at(&self.terrain, 0.0) - torso_min, (z + start.lane) as f32)
        } else {
            Vector::new(-cx as f32, SPAWN_GAP - min_y + base + start.lift as f32, (z + start.lane) as f32)
        };
        // Turned around the vertical through its middle; not at all when straight, to the last bit.
        let turn = (start.yaw != 0.0).then(|| Rotation::from_rotation_y((start.yaw as f32).to_radians()));
        let pivot = Vector::new(0.0, 0.0, shift.z);

        let groups = InteractionGroups::new(BODY, GROUND, InteractionTestMode::And);
        let (mut bodies, mut legs, mut pieces) = (Vec::new(), Vec::new(), Vec::new());
        for (b, ms) in plan.bodies.iter().zip(&meshes) {
            let mut pose = Pose::from_parts(b.rest.translation + shift, b.rest.rotation);
            if let Some(r) = turn {
                pose = Pose::from_parts(pivot + r * (pose.translation - pivot), r * pose.rotation);
            }
            let rb = if plan.fixed && bodies.is_empty() { RigidBodyBuilder::fixed() } else { RigidBodyBuilder::dynamic() };
            let rb = rb.pose(pose).can_sleep(false);
            let h = self.world.bodies.insert(rb);
            for (col, m) in b.colliders.iter().zip(ms) {
                let builder = match &col.shape {
                    Shape3::Cuboid(hf) => ColliderBuilder::cuboid(hf[0], hf[1], hf[2]),
                    Shape3::Cylinder { half_height, radius } => ColliderBuilder::cylinder(*half_height, *radius),
                    Shape3::Ball(r) => ColliderBuilder::ball(*r),
                    Shape3::Hull { points, .. } => ColliderBuilder::convex_hull(points).unwrap_or_else(|| ColliderBuilder::ball(0.01)),
                };
                // A mass with no shape touches nothing.
                let builder = builder.position(col.local).friction(rules.friction as f32).collision_groups(if col.solid { groups } else { InteractionGroups::none() });
                let builder = match col.mass {
                    Some(m) => builder.mass(m),
                    None => builder.density(DENSITY as f32),
                };
                self.world.colliders.insert_with_parent(builder, h, &mut self.world.bodies);
                if col.solid {
                    pieces.push(Piece { body: h, local: col.local, mesh: m.clone() });
                }
            }
            bodies.push(h);
            legs.push(b.leg);
        }

        let (mut drives, mut osc) = (Vec::new(), Vec::new());
        for j in &plan.joints {
            let mut g: GenericJoint = match j.kind {
                JointKind::Revolute => {
                    let mut b = RevoluteJointBuilder::new(Vector::X).contacts_enabled(false);
                    if let Some(l) = j.limits {
                        b = b.limits(l);
                    }
                    b.motor_model(MotorModel::ForceBased).motor_position(0.0, j.stiffness, j.damping).motor_max_force(j.max_force).into()
                }
                JointKind::Prismatic => {
                    let mut b = PrismaticJointBuilder::new(Vector::X).contacts_enabled(false);
                    if let Some(l) = j.limits {
                        b = b.limits(l);
                    }
                    b.motor_model(MotorModel::ForceBased).motor_position(0.0, j.stiffness, j.damping).motor_max_force(j.max_force).into()
                }
            };
            // At rest the two frames coincide.
            g.set_local_frame1(j.frame1);
            g.set_local_frame2(j.frame2);
            let joint = self.world.impulse_joints.insert(bodies[j.parent], bodies[j.child], g, true);
            let axis = if j.kind == JointKind::Revolute { JointAxis::AngX } else { JointAxis::LinX };
            drives.push(Drive { joint, axis, limits: j.limits, sign: j.sign, stiffness: j.stiffness, damping: j.damping });
            osc.push(j.osc);
        }
        let start = self.com_of(&bodies);
        let cpg = Cpg3::new(plan.frequency, plan.coupling, osc, &plan.couplings);
        // The tip: the middle of the far end of the last part.
        let last = plan.bodies.len() - 1;
        let far = plan.bodies[last].colliders.iter().zip(&meshes[last]).flat_map(|(col, m)| m.points.iter().map(|p| col.local.transform_point(*p).x).collect::<Vec<f32>>()).fold(0.0, f32::max);
        let tip = (bodies[last], Vector::new(far, 0.0, 0.0));
        let tip_rest = self.world.bodies[tip.0].position().transform_point(tip.1);
        self.racers.push(Racer { name: plan.name, bodies, legs, pieces, drives, cpg, start, tip, tip_rest, fixed: plan.fixed, drawn: 0.0, around: None });
    }

    /// Advance the CPGs and the physics by one `rules.dt`.
    pub fn step(&mut self) {
        let dt = self.rules.dt;
        for r in &mut self.racers {
            r.cpg.step(dt);
            for (k, d) in r.drives.iter().enumerate() {
                let cmd = r.cpg.output(k);
                let mut target = d.sign * cmd.angle;
                if let Some(l) = d.limits {
                    target = target.clamp(l[0] as f64, l[1] as f64);
                }
                if let Some(j) = self.world.impulse_joints.get_mut(d.joint, false) {
                    j.data.set_motor(d.axis, target as f32, (d.sign * cmd.velocity) as f32, d.stiffness, d.damping);
                }
            }
        }
        self.world.step();
        self.time += dt;
        // What the tips draw: each bit counted by how near the circle the tip
        // is, and no faster than `DRAW_PACE`.
        use std::f64::consts::{PI, TAU};
        for k in 0..self.racers.len() {
            let (around, near) = self.drawing(k);
            if let Some(l) = self.racers[k].around {
                let most = TAU * DRAW_PACE * dt;
                self.racers[k].drawn += near * ((around - l + PI).rem_euclid(TAU) - PI).clamp(-most, most) / TAU;
            }
            self.racers[k].around = Some(around);
        }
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

    /// The physics of racer `k` blew up: the whole of it or a part moving or
    /// spinning faster than motors this size can make it. Evolution finds
    /// such glitches at once, and they would win every task.
    pub fn is_broken(&self, k: usize) -> bool {
        let (mut m, mut p) = (0.0, Vector::ZERO);
        for &h in &self.racers[k].bodies {
            let b = &self.world.bodies[h];
            m += b.mass() as f64;
            p += b.linvel() * b.mass();
        }
        self.com(k).iter().any(|v| !v.is_finite() || v.abs() > 1e4)
            || p.length() as f64 / m > MAX_BODY_SPEED
            || self.racers[k].bodies.iter().any(|&h| {
                let b = &self.world.bodies[h];
                b.linvel().length() > MAX_SPEED || b.angvel().length() > MAX_SPIN
            })
    }

    /// Every shape of every racer, where it is now.
    pub fn pieces(&self) -> Vec<PieceView> {
        let mut out = Vec::new();
        for (k, r) in self.racers.iter().enumerate() {
            for p in &r.pieces {
                out.push(PieceView { racer: k, pose: *self.world.bodies[p.body].position() * p.local, mesh: p.mesh.clone() });
            }
        }
        out
    }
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
pub fn run_upright(c: &Creature3, rules: &Rules, start: Start) -> Upright {
    let mut w = World3::alone(c, rules, start);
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
        let mut lowest = f32::INFINITY;
        for p in &self.racers[k].pieces {
            let at = *self.world.bodies[p.body].position() * p.local;
            for c in &p.mesh.points {
                let q = at.transform_point(*c);
                lowest = lowest.min(q.y - height_at(&self.terrain, q.x));
            }
        }
        lowest as f64
    }

    /// Which way racer `k`'s body points, around the vertical (rad): 0 along
    /// the track, growing as it turns left.
    /// Where the tip of racer `k` is: the far end of its last part.
    pub fn tip(&self, k: usize) -> Vector {
        let (h, p) = self.racers[k].tip;
        self.world.bodies[h].position().transform_point(p)
    }

    /// Where the tip of racer `k` is on its drawing: the angle around the
    /// circle (rad), and how near the circle it is (1 on it, 0 far off).
    pub fn drawing(&self, k: usize) -> (f64, f64) {
        let r = &self.racers[k];
        let base = *self.world.bodies[r.bodies[0]].rotation();
        let d = base.inverse() * (self.tip(k) - r.tip_rest);
        let radius = d.z.hypot(d.y);
        let near = (-((radius - DRAW_RADIUS) / DRAW_NEAR).powi(2) - (d.x / DRAW_NEAR).powi(2)).exp();
        ((d.y as f64).atan2(d.z as f64), near as f64)
    }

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
pub fn run_jump(c: &Creature3, rules: &Rules, start: Start) -> f64 {
    let mut w = World3::alone(c, rules, start);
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
pub fn run_turn(c: &Creature3, rules: &Rules, start: Start) -> f64 {
    let mut w = World3::alone(c, rules, start);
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

/// Radius of the circles an arm draws (m), and how near them counts.
pub const DRAW_RADIUS: f32 = 0.1;
const DRAW_NEAR: f32 = 0.04;
/// The fastest drawing that counts (turns a second): faster scores no more.
const DRAW_PACE: f64 = 1.0;

/// Draw circles with the tip: around where the tip is at the start, upright
/// and across the arm (as on a wall in front of it). The turns drawn one way,
/// each bit counted by how near the circle the tip is, and no faster than
/// `DRAW_PACE`.
pub fn run_draw(c: &Creature3, rules: &Rules, start: Start) -> f64 {
    let mut w = World3::alone(c, rules, start);
    let steps = (rules.race_time / rules.dt).round() as usize;
    for _ in 0..steps {
        w.step();
        if w.is_broken(0) {
            return 0.0;
        }
    }
    w.racers[0].drawn.abs()
}

/// The pushes of a standing test: every `PUSH_EVERY` seconds, from a turning
/// direction (front, side, back, other side, and between).
pub fn push_direction(n: usize) -> [f64; 2] {
    let a = n as f64 * 3.0 * std::f64::consts::FRAC_PI_4;
    [a.cos(), a.sin()]
}

/// Stand on the legs for `rules.race_time` while being pushed every few
/// seconds; `distance` is how far it got pushed (or walked) from its start.
pub fn run_stand(c: &Creature3, rules: &Rules, start: Start) -> Upright {
    let mut w = World3::alone(c, rules, start);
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
pub fn run_race(c: &Creature3, rules: &Rules, start: Start) -> f64 {
    let mut w = World3::alone(c, rules, start);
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

    #[test]
    fn an_arm_stays_on_its_base_and_the_trained_one_draws_circles() {
        let rules = rules3d();
        let arm = load("creatures3d/robot-arm.toml");
        let mut w = World3::alone(&arm, &rules, Start::EXACT);
        let base = w.world.bodies[w.racers[0].bodies[0]].translation();
        for _ in 0..300 {
            w.step();
        }
        assert_eq!(w.world.bodies[w.racers[0].bodies[0]].translation(), base, "the base moved");
        assert!(w.tip(0) != w.racers[0].tip_rest, "the arm did not move");
        // Untrained it hardly draws; trained, nearly a circle a second.
        assert!(run_draw(&arm, &rules, Start::EXACT) < 1.0);
        let trained = run_draw(&load("creatures3d/robot-arm-draw.toml"), &rules, Start::EXACT);
        assert!(trained > 12.0, "{trained}");
        // A walking dog's tip (a back foot) leaves its circle behind.
        assert!(run_draw(&load("creatures3d/dog.toml"), &rules, Start::EXACT) < 1.0);
    }
    use std::path::Path;

    fn load(name: &str) -> Creature3 {
        Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
    }

    #[test]
    fn a_creature_stands_on_the_ground_and_its_pairs_are_mirror_images() {
        let c = load("creatures3d/dog.toml");
        let w = World3::race(std::slice::from_ref(&c), &Rules::default());
        let pieces = w.pieces();
        let lowest = pieces.iter().flat_map(|b| b.mesh.points.iter().map(|k| b.pose.transform_point(*k).y)).fold(f32::INFINITY, f32::min);
        assert!((lowest - SPAWN_GAP).abs() < 1e-4, "lowest corner at {lowest}");
        // Each mirror copy is the reflection of its original across the creature's middle.
        let parts = c.parts();
        let z0 = pieces[0].pose.translation.z;
        for (i, p) in parts.iter().enumerate().filter(|(_, p)| p.mirrored) {
            let twin = parts.iter().position(|q| !q.mirrored && q.segment == p.segment).unwrap();
            let (a, b) = (pieces[i].pose.translation, pieces[twin].pose.translation);
            assert!((a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5 && ((a.z - z0) + (b.z - z0)).abs() < 1e-5, "part {i}: {a:?} vs {b:?}");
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
                for b in w.pieces() {
                    for k in &b.mesh.points {
                        let p = b.pose.transform_point(*k);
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
        let rex = run_upright(&load("creatures3d/trex.toml"), &rules, Start::EXACT);
        assert!(rex.fell && rex.standing < 5.0, "{rex:?}");
        let trotter = run_upright(&load("creatures3d/trotter.toml"), &rules, Start::EXACT);
        assert!(!trotter.fell && trotter.distance > 5.0, "{trotter:?}");
        // The trained one stays on its two legs, and walks.
        let walker = run_upright(&load("creatures3d/rex.toml"), &rules, Start::EXACT);
        assert!(!walker.fell && walker.distance > 5.0, "{walker:?}");
        // A worm has no legs: it is down from the start.
        assert!(run_upright(&load("creatures3d/worm.toml"), &rules, Start::EXACT).fell);
    }

    #[test]
    fn pushes_move_a_creature_that_does_not_hold_its_ground() {
        let rules = rules3d();
        // The pushes are real: the trotter is shoved (and walks) far from where it stood...
        let trotter = run_stand(&load("creatures3d/trotter.toml"), &rules, Start::EXACT);
        assert!(trotter.distance > 1.0, "{trotter:?}");
        // ...while the stander, evolved for it, stays up and in place.
        let stander = run_stand(&load("creatures3d/stander.toml"), &rules, Start::EXACT);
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
        assert!(run_jump(&load("creatures3d/worm.toml"), &rules, Start::EXACT) < 0.01);
        let h = run_jump(&load("creatures3d/jumper.toml"), &rules, Start::EXACT);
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
        let spinner = run_turn(&load("creatures3d/spinner.toml"), &rules, Start::EXACT);
        assert!(spinner.abs() > 720.0, "{spinner}");
        // A creature with no legs is down from the start: it does not turn.
        assert_eq!(run_turn(&load("creatures3d/worm.toml"), &rules, Start::EXACT), 0.0);
    }

    #[test]
    fn a_race_is_the_same_every_time_and_stays_sane() {
        let rules = Rules { race_time: 5.0, ..Rules::default() };
        for name in ["creatures3d/dog.toml", "../arena/creatures/worm.toml"] {
            let c = load(name);
            let a = run_race(&c, &rules, Start::EXACT);
            assert!(a.is_finite() && a > -5.0 && a < 50.0, "{name}: {a}");
            assert_eq!(a, run_race(&c, &rules, Start::EXACT), "{name}");
        }
    }
}
