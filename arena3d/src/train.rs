//! Evolution for 3D creatures, at the three levels of the 2D arena:
//!
//! - `brain`: how the body moves. Genes in [0, 1]: the frequency, then for
//!   every joint its amplitude, offset and phase, and for a pair of legs the
//!   phase between left and right. A genetic algorithm.
//! - `body`: also the body, segment by segment: its length, width and depth,
//!   where it is attached (along and across its parent), its rest angle,
//!   splay and joint axis. The same genetic algorithm, more genes.
//! - `structure`: the body plan itself: segments are added, removed, paired
//!   and unpaired, and every number mutates. A (μ + λ) evolution strategy on
//!   whole creatures, since they differ in their number of genes.
//!
//! A creature that breaks the rules scores −1000; one that is over the volume
//! budget is first shrunk to fit. The fitness is the mean score over its
//! trials: the environments it trains on, each from a few starts (see
//! [`trials`]), so that a gait that only works from one exact start loses.
//!
//! [`auto_train`] does it all for a student: movement first, then the body,
//! each stage checked on starts it never trained on, the best kept.

use crate::creature3::{joint_ranges, Axis, Creature3, JointBrain, Segment3, MAX_PARTS, MAX_VOLUME};
use crate::sim3::{run_draw, run_jump, run_race, run_stand, run_turn, run_upright, Start};
use crate::urdf::Robot;
use cpg_arena::creature::{Meta, Rules};
use cpg_arena::sim::hash01;
use rayon::prelude::*;

/// What a creature is trained to do. More tasks (jumping, turning, carrying)
/// only need a score here: the creature, the physics and the evolution stay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Task {
    /// Go forward as far as possible.
    Race,
    /// Go forward on the legs: anything else touching the ground ends it.
    Upright,
    /// Stand on the legs, pushed from every side every few seconds, and stay put.
    Stand,
    /// Jump: get the whole body as high off the ground as possible.
    Jump,
    /// Turn around, either way, as much as possible.
    Turn,
    /// A robot arm: draw circles with its tip, around where the tip starts.
    Draw,
}

impl Task {
    /// The score of one try on `rules` from `start` (higher is better).
    pub fn score(self, c: &Creature3, rules: &Rules, start: Start) -> f64 {
        match self {
            Task::Race => run_race(c, rules, start),
            Task::Upright => run_upright(c, rules, start).score(),
            // A point per second up, minus the metres pushed (or wandered) away.
            Task::Stand => {
                let u = run_stand(c, rules, start);
                u.standing - u.distance - if u.fell { 2.0 } else { 0.0 }
            }
            // Centimetres of the highest jump.
            Task::Jump => 100.0 * run_jump(c, rules, start),
            // Degrees turned, either way.
            Task::Turn => run_turn(c, rules, start).abs(),
            // Circles drawn.
            Task::Draw => run_draw(c, rules, start),
        }
    }

    /// What the score counts.
    pub fn unit(self) -> &'static str {
        match self {
            Task::Race | Task::Upright => "m",
            Task::Stand => "points",
            Task::Jump => "cm",
            Task::Turn => "°",
            Task::Draw => "turns",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Task::Race => "race",
            Task::Upright => "upright",
            Task::Stand => "stand",
            Task::Jump => "jump",
            Task::Turn => "turn",
            Task::Draw => "draw",
        }
    }

    pub const ALL: [Task; 6] = [Task::Race, Task::Upright, Task::Stand, Task::Jump, Task::Turn, Task::Draw];
}

/// One try: a track and how the creature starts on it.
#[derive(Clone, Debug)]
pub struct Trial {
    pub rules: Rules,
    pub start: Start,
}

/// `n` starts other than the exact one: every other one as a race in the
/// viewer starts (in some lane, straight, as low as it can start: right at
/// the distance where the physics sees a contact, where a gait trained only
/// a little higher can fall at once), the others a little off (moved up to
/// 1.5 m across, up to 3 cm higher, turned up to 10°). From `seed`.
pub fn other_starts(n: usize, seed: u64) -> Vec<Start> {
    let mut rand = Random { seed: seed ^ 0x5eed_57a7, count: 0 };
    (0..n)
        .map(|i| {
            if i % 2 == 0 {
                Start { lane: lerp(rand.next(), [-6.0, 6.0]), lift: 0.0, yaw: 0.0 }
            } else {
                Start { lane: lerp(rand.next(), [-1.5, 1.5]), lift: lerp(rand.next(), [0.0, 0.03]), yaw: lerp(rand.next(), [-10.0, 10.0]) }
            }
        })
        .collect()
}
/// The tries of training: every environment from the exact start and from
/// `starts - 1` others, the same ones for every creature, from `seed`.
pub fn trials(envs: &[Rules], starts: usize, seed: u64) -> Vec<Trial> {
    let others = other_starts(starts.max(1) - 1, seed);
    envs.iter().flat_map(|r| std::iter::once(Start::EXACT).chain(others.iter().copied()).map(|start| Trial { rules: r.clone(), start })).collect()
}

/// What creatures are scored on, generation after generation.
#[derive(Clone, Debug)]
pub enum Tries {
    /// The same tries every generation.
    Fixed(Vec<Trial>),
    /// Every environment from `starts` starts a little off the exact one, new
    /// ones every generation (the best of the last one tried again on them):
    /// evolution cannot learn a few starts by heart, only to move well from any.
    Fresh { envs: Vec<Rules>, starts: usize, seed: u64 },
}

impl Tries {
    fn at(&self, generation: usize) -> Vec<Trial> {
        match self {
            Tries::Fixed(t) => t.clone(),
            Tries::Fresh { envs, starts, seed } => {
                let others = other_starts(*starts, seed.wrapping_add(generation as u64 * 104_729));
                envs.iter().flat_map(|r| others.iter().map(|&start| Trial { rules: r.clone(), start })).collect()
            }
        }
    }

    fn fresh(&self) -> bool {
        matches!(self, Tries::Fresh { .. })
    }

    /// More tries, to tell the steady from the lucky: every environment
    /// from `n` other starts (the fixed tries as they are).
    fn more(&self, k: u64, n: usize) -> Vec<Trial> {
        match self {
            Tries::Fixed(t) => t.clone(),
            Tries::Fresh { envs, seed, .. } => {
                let others = other_starts(n, seed.wrapping_add(0x00a1_0000_0000).wrapping_add(k * 7_368_787));
                envs.iter().flat_map(|r| others.iter().map(|&start| Trial { rules: r.clone(), start })).collect()
            }
        }
    }
}

/// Generations between two looks at the best so far, and the starts it is tried from then.
const KEEP_EVERY: usize = 8;
const KEEP_STARTS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Level {
    Brain,
    Body,
    Structure,
}

const AXES: [Axis; 3] = [Axis::Pitch, Axis::Yaw, Axis::Roll];

fn lerp(g: f64, r: [f64; 2]) -> f64 {
    r[0] + g.clamp(0.0, 1.0) * (r[1] - r[0])
}

fn unlerp(v: f64, r: [f64; 2]) -> f64 {
    ((v - r[0]) / (r[1] - r[0])).clamp(0.0, 1.0)
}

fn wrap(phase: f64) -> f64 {
    (phase + 180.0).rem_euclid(360.0) - 180.0
}

/// The genes of a URDF robot (its brain only: its body is its file): every
/// joint's amplitude, offset and phase, a pair's second joint moving as the
/// first, mirrored, a gene later.
fn encode_robot(c: &Creature3, robot: &Robot, rules: &Rules) -> Vec<f64> {
    let mut genes = vec![unlerp(c.brain.frequency, rules.frequency)];
    for (k, j) in robot.joints.iter().enumerate() {
        if j.twin_of.is_some() {
            continue;
        }
        let b = robot.brain_of(k, &c.joints);
        let (amp, off) = joint_ranges(j.kind, rules);
        genes.extend([unlerp(b.amplitude, amp), unlerp(b.offset, off), unlerp(wrap(b.phase), [-180.0, 180.0])]);
        if let Some(t) = j.twin {
            let shift = robot.brain_of(t, &c.joints).phase - b.phase;
            genes.push(unlerp(shift.rem_euclid(360.0), [0.0, 360.0]));
        }
    }
    genes
}

fn decode_robot(c: &mut Creature3, robot: &Robot, genes: &[f64], rules: &Rules) {
    let mut g = genes.iter().copied();
    let mut next = || g.next().unwrap_or(0.5);
    c.brain.frequency = lerp(next(), rules.frequency);
    c.joints.clear();
    for j in &robot.joints {
        if j.twin_of.is_some() {
            continue;
        }
        let (amp, off) = joint_ranges(j.kind, rules);
        let b = JointBrain { amplitude: lerp(next(), amp), offset: lerp(next(), off), phase: lerp(next(), [-180.0, 180.0]) };
        c.joints.insert(j.name.clone(), b);
        if let Some(t) = j.twin {
            let twin = &robot.joints[t];
            let offset = (twin.mirror_sign * b.offset).clamp(off[0], off[1]);
            c.joints.insert(twin.name.clone(), JointBrain { amplitude: b.amplitude, offset, phase: wrap(b.phase + lerp(next(), [0.0, 360.0])) });
        }
    }
}

/// The genes of `c` at `level` (brain or body).
pub fn encode(c: &Creature3, rules: &Rules, level: Level) -> Vec<f64> {
    if let Some(robot) = &c.robot {
        return encode_robot(c, robot, rules);
    }
    let mut genes = vec![unlerp(c.brain.frequency, rules.frequency)];
    for (i, s) in c.segments.iter().enumerate() {
        if i > 0 {
            genes.extend([unlerp(s.amplitude, rules.amplitude), unlerp(s.offset, rules.offset), unlerp(wrap(s.phase), [-180.0, 180.0])]);
            if s.mirror {
                genes.push(unlerp(s.mirror_phase.rem_euclid(360.0), [0.0, 360.0]));
            }
        }
        if level != Level::Brain {
            let depth = if s.depth > 0.0 { s.depth } else { s.width };
            genes.extend([unlerp(s.length, rules.length), unlerp(s.width, rules.width), unlerp(depth, rules.width)]);
            if i > 0 {
                let axis = AXES.iter().position(|&a| a == s.axis).unwrap_or(0);
                genes.extend([
                    unlerp(s.attach, [-1.0, 1.0]),
                    unlerp(s.side, [-1.0, 1.0]),
                    unlerp(s.angle, rules.angle),
                    unlerp(s.splay, [-90.0, 90.0]),
                    (axis as f64 + 0.5) / 3.0,
                ]);
            }
        }
    }
    genes
}

/// `template` with `genes` (from [`encode`] at the same level).
pub fn decode(template: &Creature3, genes: &[f64], rules: &Rules, level: Level) -> Creature3 {
    let mut c = template.clone();
    if let Some(robot) = &template.robot {
        decode_robot(&mut c, robot, genes, rules);
        return c;
    }
    let mut g = genes.iter().copied();
    let mut next = || g.next().unwrap_or(0.5);
    c.brain.frequency = lerp(next(), rules.frequency);
    for (i, s) in c.segments.iter_mut().enumerate() {
        if i > 0 {
            s.amplitude = lerp(next(), rules.amplitude);
            s.offset = lerp(next(), rules.offset);
            s.phase = lerp(next(), [-180.0, 180.0]);
            if s.mirror {
                s.mirror_phase = lerp(next(), [0.0, 360.0]);
            }
        }
        if level != Level::Brain {
            s.length = lerp(next(), rules.length);
            s.width = lerp(next(), rules.width);
            s.depth = lerp(next(), rules.width);
            if i > 0 {
                s.attach = lerp(next(), [-1.0, 1.0]);
                s.side = lerp(next(), [-1.0, 1.0]);
                s.angle = lerp(next(), rules.angle);
                s.splay = lerp(next(), [-90.0, 90.0]);
                s.axis = AXES[((next() * 3.0) as usize).min(2)];
            }
        }
    }
    if level != Level::Brain {
        fit_budget(&mut c, rules);
    }
    c
}

/// Shrink a creature that is over the volume budget, every box alike, to fit.
pub fn fit_budget(c: &mut Creature3, rules: &Rules) {
    let volume: f64 = c.parts().iter().map(|p| 8.0 * p.half[0] * p.half[1] * p.half[2]).sum();
    if volume > MAX_VOLUME {
        let f = (MAX_VOLUME / volume).cbrt() * 0.999;
        for s in &mut c.segments {
            let depth = if s.depth > 0.0 { s.depth } else { s.width };
            s.length = (s.length * f).max(rules.length[0]);
            s.width = (s.width * f).max(rules.width[0]);
            s.depth = (depth * f).max(rules.width[0]);
        }
    }
}

/// Mean score of `task` over `trials`; −1000 for a creature that breaks the rules.
pub fn fitness(c: &Creature3, trials: &[Trial], task: Task) -> f64 {
    if c.validate(&trials[0].rules).is_err() {
        return -1000.0;
    }
    trials.iter().map(|t| task.score(c, &t.rules, t.start)).sum::<f64>() / trials.len() as f64
}

pub struct Progress {
    pub generation: usize,
    pub evaluations: usize,
    pub best: f64,
    pub mean: f64,
}

/// A stream of random numbers in [0, 1) from a seed.
struct Random {
    seed: u64,
    count: i64,
}

impl Random {
    fn next(&mut self) -> f64 {
        self.count += 1;
        hash01(self.count, self.seed)
    }
}

/// Evolve `template` at `level` for `budget` creatures, each tried on every
/// one of `envs`; returns the best creature and its fitness. `report` hears
/// of every generation and stops the evolution by answering false (the best
/// so far is returned). A URDF robot's body is its file: it evolves at the
/// brain level only.
pub fn evolve(template: &Creature3, envs: &Tries, level: Level, task: Task, budget: usize, seed: u64, report: impl FnMut(&Progress) -> bool) -> (Creature3, f64) {
    let mut rand = Random { seed, count: 0 };
    let level = if template.robot.is_some() { Level::Brain } else { level };
    match level {
        Level::Structure => evolve_structure(template, envs, task, budget, &mut rand, report),
        _ => evolve_genes(template, envs, level, task, budget, &mut rand, report),
    }
}

fn evolve_genes(template: &Creature3, tries: &Tries, level: Level, task: Task, budget: usize, rand: &mut Random, mut report: impl FnMut(&Progress) -> bool) -> (Creature3, f64) {
    let mut envs = tries.at(0);
    let rules = &envs[0].rules.clone();
    let start = encode(template, rules, level);
    let dim = start.len();
    let (pop_size, elite) = (32, 4);
    let mut pop: Vec<Vec<f64>> = vec![start];
    while pop.len() < pop_size {
        pop.push((0..dim).map(|_| rand.next()).collect());
    }
    let score = |pop: &[Vec<f64>], envs: &[Trial]| -> Vec<f64> { pop.par_iter().map(|g| fitness(&decode(template, g, rules, level), envs, task)).collect() };
    let mut fit = score(&pop, &envs);
    let mut evaluations = pop.len();
    let mut generation = 0;
    loop {
        let mut order: Vec<usize> = (0..pop.len()).collect();
        order.sort_by(|&a, &b| fit[b].total_cmp(&fit[a]));
        let go = report(&Progress { generation, evaluations, best: fit[order[0]], mean: fit.iter().sum::<f64>() / fit.len() as f64 });
        if !go || evaluations + pop_size - elite > budget {
            return (decode(template, &pop[order[0]], rules, level), fit[order[0]]);
        }
        // Tournament of three, uniform crossover, mutation of a few genes.
        let mut children = Vec::new();
        while children.len() < pop_size - elite {
            let mut pick = || (0..3).map(|_| (rand.next() * pop.len() as f64) as usize % pop.len()).max_by(|&a, &b| fit[a].total_cmp(&fit[b])).unwrap();
            let (a, b) = (pick(), pick());
            let child: Vec<f64> = (0..dim)
                .map(|i| {
                    let mut g = if rand.next() < 0.5 { pop[a][i] } else { pop[b][i] };
                    if rand.next() < 2.0 / dim as f64 + 0.1 {
                        g += 0.2 * (rand.next() + rand.next() + rand.next() - 1.5);
                    }
                    g.clamp(0.0, 1.0)
                })
                .collect();
            children.push(child);
        }
        generation += 1;
        envs = tries.at(generation);
        let child_fit = score(&children, &envs);
        evaluations += children.len();
        let next_pop: Vec<Vec<f64>> = order[..elite].iter().map(|&i| pop[i].clone()).collect();
        // New tries: the best of the last generation are tried again on them.
        let mut next_fit: Vec<f64> = if tries.fresh() { score(&next_pop, &envs) } else { order[..elite].iter().map(|&i| fit[i]).collect() };
        evaluations += if tries.fresh() { elite } else { 0 };
        let mut next = next_pop;
        next.extend(children);
        next_fit.extend(child_fit);
        (pop, fit) = (next, next_fit);
    }
}

/// A standard normal number, from two uniform ones (Box-Muller).
fn normal(rand: &mut Random) -> f64 {
    let (u, v) = (rand.next().max(1e-12), rand.next());
    (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
}

/// Eigenvalues and eigenvectors (columns) of a symmetric matrix (Jacobi).
fn eigen(a: &[Vec<f64>]) -> (Vec<f64>, Vec<Vec<f64>>) {
    let n = a.len();
    let mut a = a.to_vec();
    let mut v: Vec<Vec<f64>> = (0..n).map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    for _ in 0..60 {
        let off: f64 = (0..n).flat_map(|i| (0..n).filter(move |&j| j != i).map(move |j| (i, j))).map(|(i, j)| a[i][j] * a[i][j]).sum();
        if off < 1e-22 {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                if a[p][q].abs() < 1e-30 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let (c, s) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
                for k in 0..n {
                    let (akp, akq) = (a[k][p], a[k][q]);
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for k in 0..n {
                    let (vkp, vkq) = (v[k][p], v[k][q]);
                    v[k][p] = c * vkp - s * vkq;
                    v[k][q] = s * vkp + c * vkq;
                }
            }
        }
    }
    ((0..n).map(|i| a[i][i]).collect(), v)
}

/// Evolve the genes of `template` at `level` (brain or body) with CMA-ES:
/// a cloud of creatures around the template that moves towards the better
/// ones and learns which way to spread. Much steadier than the genetic
/// algorithm. `spread` is how far the first cloud reaches (genes are 0 to 1).
/// The tries change every generation with `Tries::Fresh`, and a creature
/// that does well from two of them may be lucky: every `KEEP_EVERY`
/// generations (and at the end) the middle of the cloud and the best of the
/// generation are tried from `KEEP_STARTS` other starts, and the steadiest
/// of all these (the mean and the worst alike) is returned, with its mean.
pub fn evolve_cma(template: &Creature3, tries: &Tries, level: Level, task: Task, spread: f64, seed: u64, mut report: impl FnMut(&Progress) -> bool) -> (Creature3, f64) {
    let mut rand = Random { seed: seed ^ 0xc3a5_c85c, count: 0 };
    let rules = tries.at(0)[0].rules.clone();
    let mut m = encode(template, &rules, level);
    let n = m.len();
    let nf = n as f64;
    let lambda = (4.0 + 3.0 * nf.ln()).floor().max(16.0) as usize;
    let mu = lambda / 2;
    let w: Vec<f64> = (0..mu).map(|i| (mu as f64 + 0.5).ln() - ((i + 1) as f64).ln()).collect();
    let sw: f64 = w.iter().sum();
    let w: Vec<f64> = w.iter().map(|x| x / sw).collect();
    let mueff = 1.0 / w.iter().map(|x| x * x).sum::<f64>();
    let cs = (mueff + 2.0) / (nf + mueff + 5.0);
    let ds = 1.0 + 2.0 * (((mueff - 1.0) / (nf + 1.0)).sqrt() - 1.0).max(0.0) + cs;
    let cc = (4.0 + mueff / nf) / (nf + 4.0 + 2.0 * mueff / nf);
    let c1 = 2.0 / ((nf + 1.3).powi(2) + mueff);
    let cmu = (1.0 - c1).min(2.0 * (mueff - 2.0 + 1.0 / mueff) / ((nf + 2.0).powi(2) + mueff));
    let chi = nf.sqrt() * (1.0 - 1.0 / (4.0 * nf) + 1.0 / (21.0 * nf * nf));
    let mut sigma = spread;
    let (mut ps, mut pc) = (vec![0.0; n], vec![0.0; n]);
    let mut c: Vec<Vec<f64>> = (0..n).map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    let (mut d, mut b) = (vec![1.0; n], c.clone());
    let score = |genes: &[Vec<f64>], envs: &[Trial]| -> Vec<f64> { genes.par_iter().map(|g| fitness(&decode(template, g, &rules, level), envs, task)).collect() };
    let (mut evaluations, mut generation) = (0, 0);
    let mut last_best: Vec<f64>;
    // The steadiest so far: its genes, its value (mean and worst alike) and its mean.
    let mut kept: Option<(Vec<f64>, f64, f64)> = None;
    let keep = |candidates: [&Vec<f64>; 2], k: u64, kept: &mut Option<(Vec<f64>, f64, f64)>| -> usize {
        let more = tries.more(k, KEEP_STARTS);
        for g in candidates {
            let s: Vec<f64> = more.par_iter().map(|t| if decode(template, g, &rules, level).validate(&rules).is_err() { -1000.0 } else { task.score(&decode(template, g, &rules, level), &t.rules, t.start) }).collect();
            let mean = s.iter().sum::<f64>() / s.len() as f64;
            let value = (mean + s.iter().copied().fold(f64::INFINITY, f64::min)) / 2.0;
            if kept.as_ref().is_none_or(|k| value > k.1) {
                *kept = Some((g.clone(), value, mean));
            }
        }
        2 * more.len()
    };
    loop {
        let envs = tries.at(generation);
        // Sample around the middle: x = m + σ B D z.
        let ys: Vec<Vec<f64>> = (0..lambda)
            .map(|_| {
                let z: Vec<f64> = (0..n).map(|_| normal(&mut rand)).collect();
                (0..n).map(|i| (0..n).map(|j| b[i][j] * d[j] * z[j]).sum()).collect()
            })
            .collect();
        let xs: Vec<Vec<f64>> = ys.iter().map(|y| (0..n).map(|i| (m[i] + sigma * y[i]).clamp(0.0, 1.0)).collect()).collect();
        let fit = score(&xs, &envs);
        evaluations += lambda;
        let mut order: Vec<usize> = (0..lambda).collect();
        order.sort_by(|&a, &b| fit[b].total_cmp(&fit[a]));
        last_best = xs[order[0]].clone();
        let mean = fit.iter().sum::<f64>() / lambda as f64;
        if generation % KEEP_EVERY == KEEP_EVERY - 1 {
            evaluations += keep([&m, &last_best], generation as u64, &mut kept);
        }
        if !report(&Progress { generation, evaluations, best: fit[order[0]], mean }) {
            break;
        }
        // The steps of the better half, as taken (after the 0..1 bounds).
        let steps: Vec<Vec<f64>> = order[..mu].iter().map(|&k| (0..n).map(|i| (xs[k][i] - m[i]) / sigma).collect()).collect();
        let yw: Vec<f64> = (0..n).map(|i| (0..mu).map(|k| w[k] * steps[k][i]).sum()).collect();
        for i in 0..n {
            m[i] = (m[i] + sigma * yw[i]).clamp(0.0, 1.0);
        }
        // C^-1/2 yw = B D^-1 Bᵀ yw.
        let bt: Vec<f64> = (0..n).map(|j| (0..n).map(|i| b[i][j] * yw[i]).sum::<f64>() / d[j]).collect();
        let inv: Vec<f64> = (0..n).map(|i| (0..n).map(|j| b[i][j] * bt[j]).sum()).collect();
        let k = (cs * (2.0 - cs) * mueff).sqrt();
        for i in 0..n {
            ps[i] = (1.0 - cs) * ps[i] + k * inv[i];
        }
        let psn = ps.iter().map(|x| x * x).sum::<f64>().sqrt();
        let hs = psn / (1.0 - (1.0 - cs).powi(2 * (generation as i32 + 1))).sqrt() < (1.4 + 2.0 / (nf + 1.0)) * chi;
        let kc = (cc * (2.0 - cc) * mueff).sqrt();
        for i in 0..n {
            pc[i] = (1.0 - cc) * pc[i] + if hs { kc * yw[i] } else { 0.0 };
        }
        let lost = if hs { 0.0 } else { cc * (2.0 - cc) };
        for i in 0..n {
            for j in 0..=i {
                let rank_mu: f64 = (0..mu).map(|k| w[k] * steps[k][i] * steps[k][j]).sum();
                let v = (1.0 - c1 - cmu) * c[i][j] + c1 * (pc[i] * pc[j] + lost * c[i][j]) + cmu * rank_mu;
                c[i][j] = v;
                c[j][i] = v;
            }
        }
        sigma = (sigma * ((cs / ds) * (psn / chi - 1.0)).exp()).clamp(1e-4, 0.5);
        let (vals, vecs) = eigen(&c);
        d = vals.iter().map(|v| v.max(1e-14).sqrt()).collect();
        b = vecs;
        generation += 1;
    }
    // The middle of the cloud and the best of the last generation, too.
    keep([&m, &last_best], u64::MAX / 2, &mut kept);
    let (genes, _, mean) = kept.expect("tried at the end");
    (decode(template, &genes, &rules, level), mean)
}
/// A changed copy of `c`: perhaps a segment added, removed, paired or
/// unpaired, then a few of its numbers moved; shrunk to the budget.
fn mutate_structure(c: &Creature3, rules: &Rules, rand: &mut Random) -> Creature3 {
    let mut c = c.clone();
    let r = rand.next();
    let n = c.segments.len();
    if r < 0.25 && c.parts().len() + 2 <= MAX_PARTS {
        // A new segment on any segment, paired when it is on a side.
        let side = [-1.0, 0.0, 1.0][(rand.next() * 3.0) as usize % 3];
        let width = lerp(rand.next(), [rules.width[0], 0.1]);
        c.segments.push(Segment3 {
            parent: (rand.next() * n as f64) as usize % n,
            attach: lerp(rand.next(), [-1.0, 1.0]),
            side,
            angle: lerp(rand.next(), rules.angle),
            splay: lerp(rand.next(), [-90.0, 90.0]),
            axis: AXES[(rand.next() * 3.0) as usize % 3],
            length: lerp(rand.next(), [rules.length[0], 0.3]),
            width,
            depth: width,
            amplitude: lerp(rand.next(), [10.0, 40.0]),
            phase: lerp(rand.next(), [-180.0, 180.0]),
            mirror: side != 0.0 && rand.next() < 0.7,
            ..Segment3::default()
        });
    } else if r < 0.4 && n > 1 {
        // Remove a segment nothing hangs off.
        let leaves: Vec<usize> = (1..n).filter(|&i| !c.segments.iter().any(|s| s.parent == i)).collect();
        if !leaves.is_empty() {
            let k = leaves[(rand.next() * leaves.len() as f64) as usize % leaves.len()];
            c.segments.remove(k);
            for s in &mut c.segments {
                if s.parent > k {
                    s.parent -= 1;
                }
            }
        }
    } else if r < 0.5 && n > 1 {
        // Pair a segment or unpair it.
        let k = 1 + (rand.next() * (n - 1) as f64) as usize % (n - 1);
        let s = &mut c.segments[k];
        s.mirror = !s.mirror;
        if s.mirror && s.side == 0.0 {
            s.side = 1.0;
        }
    }
    let mut genes = encode(&c, rules, Level::Body);
    let dim = genes.len();
    for g in &mut genes {
        if rand.next() < 3.0 / dim as f64 {
            *g = (*g + 0.25 * (rand.next() + rand.next() + rand.next() - 1.5)).clamp(0.0, 1.0);
        }
    }
    decode(&c, &genes, rules, Level::Body)
}

fn evolve_structure(template: &Creature3, tries: &Tries, task: Task, budget: usize, rand: &mut Random, mut report: impl FnMut(&Progress) -> bool) -> (Creature3, f64) {
    let mut envs = tries.at(0);
    let rules = &envs[0].rules.clone();
    let (mu, lambda) = (8, 24);
    let mut start = template.clone();
    fit_budget(&mut start, rules);
    let mut pop: Vec<Creature3> = vec![start];
    while pop.len() < mu {
        let m = mutate_structure(&pop[0], rules, rand);
        pop.push(m);
    }
    let mut fit: Vec<f64> = pop.par_iter().map(|c| fitness(c, &envs, task)).collect();
    let mut evaluations = pop.len();
    let mut generation = 0;
    loop {
        let mut order: Vec<usize> = (0..pop.len()).collect();
        order.sort_by(|&a, &b| fit[b].total_cmp(&fit[a]));
        order.truncate(mu);
        let go = report(&Progress { generation, evaluations, best: fit[order[0]], mean: order.iter().map(|&i| fit[i]).sum::<f64>() / mu as f64 });
        if !go || evaluations + lambda > budget {
            return (pop[order[0]].clone(), fit[order[0]]);
        }
        let parents: Vec<Creature3> = order.iter().map(|&i| pop[i].clone()).collect();
        let children: Vec<Creature3> = (0..lambda).map(|_| mutate_structure(&parents[(rand.next() * mu as f64) as usize % mu], rules, rand)).collect();
        generation += 1;
        envs = tries.at(generation);
        let parent_fit: Vec<f64> = if tries.fresh() { parents.par_iter().map(|c| fitness(c, &envs, task)).collect() } else { order.iter().map(|&i| fit[i]).collect() };
        let child_fit: Vec<f64> = children.par_iter().map(|c| fitness(c, &envs, task)).collect();
        evaluations += lambda + if tries.fresh() { mu } else { 0 };
        (pop, fit) = (parents.into_iter().chain(children).collect(), parent_fit.into_iter().chain(child_fit).collect());
    }
}

/// How long automatic training goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Effort {
    /// A minute.
    Quick,
    /// Five minutes.
    Normal,
    /// A quarter of an hour.
    Long,
}

impl Effort {
    pub const ALL: [Effort; 3] = [Effort::Quick, Effort::Normal, Effort::Long];

    /// Seconds of training (a faster computer tries more creatures in them).
    pub fn seconds(self) -> f64 {
        match self {
            Effort::Quick => 60.0,
            Effort::Normal => 300.0,
            Effort::Long => 900.0,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Effort::Quick => "quick",
            Effort::Normal => "normal",
            Effort::Long => "long",
        }
    }
}

/// Starts per environment of automatic training (new ones every generation),
/// and others to check it on. Two: twice the generations of four, in the
/// same time, and as steady on new starts.
pub const TRAIN_STARTS: usize = 2;
/// Fixed starts per environment of the GA in automatic training.
pub const GA_STARTS: usize = 4;
pub const CHECK_STARTS: usize = 8;

/// How a creature does from starts it never trained on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Check {
    pub mean: f64,
    pub worst: f64,
}

impl Check {
    /// One number to compare by: the worst try counts as much as all the others.
    pub fn value(&self) -> f64 {
        (self.mean + self.worst) / 2.0
    }
}

/// Try `c` at `task` on every environment, from `CHECK_STARTS` starts that
/// training never uses.
pub fn check(c: &Creature3, envs: &[Rules], task: Task) -> Check {
    if c.validate(&envs[0]).is_err() {
        return Check { mean: -1000.0, worst: -1000.0 };
    }
    let starts = other_starts(CHECK_STARTS, 0xc4ec_0000);
    let tries: Vec<(&Rules, Start)> = envs.iter().flat_map(|r| starts.iter().map(move |&s| (r, s))).collect();
    let scores: Vec<f64> = tries.par_iter().map(|(r, s)| task.score(c, r, *s)).collect();
    Check { mean: scores.iter().sum::<f64>() / scores.len() as f64, worst: scores.iter().copied().fold(f64::INFINITY, f64::min) }
}

/// How long training goes on: seconds, or creatures tried (the same
/// creature every time, for tests).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    Seconds(f64),
    Creatures(usize),
}

/// Where automatic training is.
#[derive(Clone, Debug)]
pub struct AutoStatus {
    /// Stage `stage` of `stages`, training `what`.
    pub stage: usize,
    pub stages: usize,
    pub what: &'static str,
    /// Creatures tried in this stage.
    pub evaluations: usize,
    /// How much of this stage is done, 0 to 1.
    pub part: f64,
    /// The best training score of the last generation.
    pub best: f64,
}

impl AutoStatus {
    /// How much of the whole training is done, 0 to 1.
    pub fn done(&self) -> f64 {
        ((self.stage as f64 + self.part.min(1.0)) / self.stages.max(1) as f64).min(1.0)
    }
}

#[derive(Clone, Debug)]
pub struct Stage {
    pub what: &'static str,
    /// How it was trained: "CMA-ES", "GA" or "evolution strategy".
    pub how: &'static str,
    pub check: Check,
    /// Better on the new starts than the best before it, so kept.
    pub kept: bool,
}

#[derive(Clone, Debug)]
pub struct AutoResult {
    /// The best creature found (the template itself when nothing beat it).
    pub creature: Creature3,
    /// The template's check, and the best one's.
    pub before: Check,
    pub check: Check,
    pub stages: Vec<Stage>,
    pub evaluations: usize,
    /// Stopped before the end.
    pub stopped: bool,
}

/// Train `template` for `task` with no knobs to turn: its movement first,
/// then (up to `level`) its body and its body plan, each stage starting from
/// the best so far, sharing `limit`. Every creature is scored from
/// `TRAIN_STARTS` starts on each of `envs`, new ones every generation; after
/// each stage the best is checked from other starts and kept only if it does
/// better there. A URDF robot trains its movement only. `report` hears how
/// far it is and stops it by answering false.
pub fn auto_train(template: &Creature3, envs: &[Rules], task: Task, level: Level, limit: Limit, seed: u64, mut report: impl FnMut(&AutoStatus) -> bool) -> AutoResult {
    let levels: &[Level] = match (template.robot.is_some(), level) {
        (true, _) | (false, Level::Brain) => &[Level::Brain],
        (false, Level::Body) => &[Level::Brain, Level::Body],
        (false, Level::Structure) => &[Level::Brain, Level::Body, Level::Structure],
    };
    // Brain and body: CMA-ES from new starts every generation, then the GA
    // from a few fixed ones, half the time each; each is checked, the better
    // kept. Neither wins every time: on Robot Bug the GA learns its starts by
    // heart, on Robot Dog CMA-ES drifts to gaits that sometimes blow up.
    let runs = |level: Level| if level == Level::Structure { 1 } else { 2 };
    let parts: usize = levels.iter().map(|&l| runs(l)).sum();
    let share = |x: f64| x / parts as f64;
    let tries = Tries::Fresh { envs: envs.to_vec(), starts: TRAIN_STARTS, seed };
    let before = check(template, envs, task);
    let (mut best, mut best_check) = (template.clone(), before);
    let (mut stages, mut evaluations, mut stopped) = (Vec::new(), 0, false);
    'levels: for (i, &level) in levels.iter().enumerate() {
        let what = match level {
            Level::Brain => "movement",
            Level::Body => "body",
            Level::Structure => "body plan",
        };
        let n = runs(level);
        for run in 0..n {
            let mut tried = 0;
            let clock = std::time::Instant::now();
            let mut follow = |p: &Progress| {
                tried = p.evaluations;
                let part = match limit {
                    Limit::Seconds(s) => clock.elapsed().as_secs_f64() / share(s),
                    Limit::Creatures(c) => p.evaluations as f64 / share(c as f64),
                };
                let go = report(&AutoStatus { stage: i, stages: levels.len(), what, evaluations: p.evaluations, part: (run as f64 + part.min(1.0)) / n as f64, best: p.best });
                stopped |= !go;
                go && part < 1.0
            };
            let run_seed = seed.wrapping_add(i as u64 * 7919 + run as u64 * 104_729);
            let (c, _, how) = match (level, run) {
                (Level::Structure, _) => {
                    let (c, f) = evolve(&best, &tries, level, task, usize::MAX, run_seed, &mut follow);
                    (c, f, "evolution strategy")
                }
                // An untrained creature is searched widely, a trained one closer around it.
                (_, 0) => {
                    let (c, f) = evolve_cma(&best, &tries, level, task, if i == 0 { 0.3 } else { 0.15 }, run_seed, &mut follow);
                    (c, f, "CMA-ES")
                }
                _ => {
                    let (c, f) = evolve(&best, &Tries::Fixed(trials(envs, GA_STARTS, run_seed)), level, task, usize::MAX, run_seed, &mut follow);
                    (c, f, "GA")
                }
            };
            evaluations += tried;
            let k = check(&c, envs, task);
            let kept = k.value() > best_check.value();
            if kept {
                (best, best_check) = (c, k);
            }
            stages.push(Stage { what, how, check: k, kept });
            if stopped {
                break 'levels;
            }
        }
    }    AutoResult { creature: best, before, check: best_check, stages, evaluations, stopped }
}

/// Where a creature trained for `task` from the file `source` goes: next to
/// it, `<name>-<task>.toml` (a file already trained for it is trained again in place).
pub fn trained_path(source: &std::path::Path, task: Task) -> std::path::PathBuf {
    let stem = source.file_stem().map_or("creature".into(), |s| s.to_string_lossy().into_owned());
    let suffix = format!("-{}", task.name());
    let stem = if stem.ends_with(&suffix) { stem } else { format!("{stem}{suffix}") };
    source.with_file_name(format!("{stem}.toml"))
}

/// The name of a creature trained for `task`: "Dog (race)".
pub fn trained_name(name: &str, task: Task) -> String {
    let suffix = format!(" ({})", task.name());
    if name.ends_with(&suffix) { name.to_string() } else { format!("{name}{suffix}") }
}
/// `c` with a note of how it was trained.
pub fn with_meta(mut c: Creature3, trained_for: &str, fitness: f64, evaluations: usize) -> Creature3 {
    c.meta = Some(Meta { trained_for: trained_for.into(), fitness, evaluations });
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn dog() -> Creature3 {
        Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d/dog.toml")).unwrap()
    }

    #[test]
    fn genes_decode_back_to_the_creature() {
        let c = dog();
        let rules = Rules::default();
        for level in [Level::Brain, Level::Body] {
            let again = decode(&c, &encode(&c, &rules, level), &rules, level);
            assert!((again.brain.frequency - c.brain.frequency).abs() < 1e-9);
            for (a, b) in again.segments.iter().zip(&c.segments) {
                let turn = (a.phase - b.phase).rem_euclid(360.0);
                assert!((a.amplitude - b.amplitude).abs() < 1e-9 && (turn < 1e-9 || turn > 360.0 - 1e-9), "{level:?}");
                assert!((a.length - b.length).abs() < 1e-9 && (a.angle - b.angle).abs() < 1e-9 && a.axis == b.axis, "{level:?}");
            }
        }
    }

    #[test]
    fn a_robot_trains_its_brain_and_pairs_move_alike() {
        let robot = Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d/robot-dog.urdf")).unwrap();
        let rules = crate::sim3::rules3d();
        let r = robot.robot.clone().unwrap();
        // One gene for the frequency, three per joint but the second of a pair, one per pair.
        let genes = encode(&robot, &rules, Level::Body);
        assert_eq!(genes.len(), 1 + 3 * 4 + 4);
        let again = decode(&robot, &genes, &rules, Level::Brain);
        for k in 0..r.joints.len() {
            let (a, b) = (r.brain_of(k, &again.joints), r.brain_of(k, &robot.joints));
            assert!((a.amplitude - b.amplitude).abs() < 1e-9 && (a.offset - b.offset).abs() < 1e-9 && (wrap(a.phase - b.phase)).abs() < 1e-6, "{k}: {a:?} vs {b:?}");
        }
        let envs = trials(&[Rules { race_time: 3.0, ..rules }], 1, 0);
        let start = fitness(&robot, &envs, Task::Race);
        let (best, d) = evolve(&robot, &Tries::Fixed(envs.clone()), Level::Structure, Task::Race, 64, 1, |_| true);
        assert!(d >= start - 1e-9 && best.robot.is_some() && best.validate(&envs[0].rules).is_ok());
        // A pair's second joint moves as the first, mirrored.
        for (k, j) in r.joints.iter().enumerate() {
            if let Some(t) = j.twin_of {
                let (a, b) = (r.brain_of(t, &best.joints), r.brain_of(k, &best.joints));
                assert!((a.amplitude - b.amplitude).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn evolution_does_not_get_worse() {
        let c = dog();
        let envs = trials(&[Rules { race_time: 3.0, ..Rules::default() }], 1, 0);
        let start = fitness(&c, &envs, Task::Race);
        for level in [Level::Brain, Level::Body, Level::Structure] {
            let (best, d) = evolve(&c, &Tries::Fixed(envs.clone()), level, Task::Race, 64, 1, |_| true);
            // The template is in the first population and the best are kept.
            assert!(d >= start - 1e-9, "{level:?}: {d} < {start}");
            assert_eq!(d, fitness(&best, &envs, Task::Race), "{level:?}");
            assert!(best.validate(&envs[0].rules).is_ok(), "{level:?}");
        }
    }

    #[test]
    fn structure_mutations_keep_a_valid_creature() {
        let rules = Rules::default();
        let mut rand = Random { seed: 7, count: 0 };
        let mut c = dog();
        let mut counts = std::collections::HashSet::new();
        for _ in 0..300 {
            c = mutate_structure(&c, &rules, &mut rand);
            counts.insert(c.segments.len());
            // Always a tree: every segment hangs off one before it.
            assert!(c.segments.iter().enumerate().skip(1).all(|(i, s)| s.parent < i));
        }
        // Segments were added and removed.
        assert!(counts.len() > 2, "{counts:?}");
    }

    #[test]
    fn automatic_training_keeps_the_best_and_stops_when_told() {
        let robot = Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d/robot-bug.urdf")).unwrap();
        let envs = [Rules { race_time: 3.0, ..crate::sim3::rules3d() }];
        let mut seen = 0;
        let r = auto_train(&robot, &envs, Task::Race, Level::Body, Limit::Creatures(160), 1, |s| {
            assert!(s.done() >= 0.0 && s.done() <= 1.0);
            seen += 1;
            true
        });
        // A robot trains its movement only; never worse than it was, on the new starts.
        assert_eq!(r.stages.iter().map(|s| s.how).collect::<Vec<_>>(), ["CMA-ES", "GA"]);
        assert!(seen > 3 && r.evaluations >= 160 && !r.stopped);
        assert!(r.check.value() >= r.before.value());
        assert_eq!(r.check, check(&r.creature, &envs, Task::Race));
        // Told to stop at once: stopped, and still a valid creature.
        let r = auto_train(&dog(), &envs, Task::Race, Level::Structure, Limit::Seconds(60.0), 1, |_| false);
        assert!(r.stopped && r.stages.len() == 1 && r.creature.validate(&envs[0]).is_ok());
        // A box creature goes through the levels: movement, then body.
        let r = auto_train(&dog(), &envs, Task::Race, Level::Body, Limit::Creatures(96), 1, |_| true);
        assert_eq!(r.stages.iter().map(|s| s.what).collect::<Vec<_>>(), ["movement", "movement", "body", "body"]);
    }

    #[test]
    fn a_creature_starts_where_its_start_says_and_the_exact_start_is_the_race() {
        use crate::sim3::{World3, LANE};
        let c = dog();
        let rules = crate::sim3::rules3d();
        // Alone from the exact start is a race of one, to the last bit.
        let (mut a, mut b) = (World3::alone(&c, &rules, Start::EXACT), World3::race(std::slice::from_ref(&c), &rules));
        for _ in 0..120 {
            a.step();
            b.step();
        }
        assert_eq!(a.com(0), b.com(0));
        // Moved across, raised and turned.
        let s = Start { lane: 0.7, lift: 0.02, yaw: 10.0 };
        let w = World3::alone(&c, &rules, s);
        let (e, m) = (World3::alone(&c, &rules, Start::EXACT).com(0), w.com(0));
        assert!((m[2] - e[2] - 0.7).abs() < 1e-3 && (m[1] - e[1] - 0.02).abs() < 1e-4 && (m[0] - e[0]).abs() < 0.05, "{e:?} {m:?}");
        assert!((w.heading(0) - 10f64.to_radians()).abs() < 1e-4, "{}", w.heading(0));
        // Training's starts: all different, within their ranges.
        let t = trials(&[rules], 4, 9);
        assert_eq!(t[0].start, Start::EXACT);
        for x in &t[1..] {
            assert!(x.start.lane.abs() <= 6.0 && (0.0..=0.03).contains(&x.start.lift) && x.start.yaw.abs() <= 10.0 && x.start != Start::EXACT);
        }
        // Every other one as a race in the viewer starts: in a lane, straight, not raised.
        assert!(t[1].start.lift == 0.0 && t[1].start.yaw == 0.0 && t[2].start.lift > 0.0);
        assert!(LANE < 6.0);
    }

    #[test]
    fn the_trained_file_goes_next_to_the_animal() {
        let p = Path::new("animals/my-bug.urdf");
        assert_eq!(trained_path(p, Task::Race), Path::new("animals/my-bug-race.toml"));
        // Trained again for the same task: the same file.
        assert_eq!(trained_path(&trained_path(p, Task::Race), Task::Race), Path::new("animals/my-bug-race.toml"));
        assert_eq!(trained_path(Path::new("dog.toml"), Task::Jump), Path::new("dog-jump.toml"));
        assert_eq!(trained_name("Bug", Task::Race), "Bug (race)");
        assert_eq!(trained_name("Bug (race)", Task::Race), "Bug (race)");
    }
}