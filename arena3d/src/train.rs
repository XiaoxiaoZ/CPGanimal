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
//! budget is first shrunk to fit. The fitness is the mean distance over the
//! environments it trains on.

use crate::creature3::{Axis, Creature3, Segment3, MAX_PARTS, MAX_VOLUME};
use crate::sim3::{run_jump, run_race, run_stand, run_turn, run_upright};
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
}

impl Task {
    /// The score of one try on `rules` (higher is better).
    pub fn score(self, c: &Creature3, rules: &Rules) -> f64 {
        match self {
            Task::Race => run_race(c, rules),
            Task::Upright => run_upright(c, rules).score(),
            // A point per second up, minus the metres pushed (or wandered) away.
            Task::Stand => {
                let u = run_stand(c, rules);
                u.standing - u.distance - if u.fell { 2.0 } else { 0.0 }
            }
            // Centimetres of the highest jump.
            Task::Jump => 100.0 * run_jump(c, rules),
            // Degrees turned, either way.
            Task::Turn => run_turn(c, rules).abs(),
        }
    }
}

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

/// The genes of `c` at `level` (brain or body).
pub fn encode(c: &Creature3, rules: &Rules, level: Level) -> Vec<f64> {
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

/// Mean score of `task` over `envs` (one try per environment); −1000 for a
/// creature that breaks the rules.
pub fn fitness(c: &Creature3, envs: &[Rules], task: Task) -> f64 {
    if c.validate(&envs[0]).is_err() {
        return -1000.0;
    }
    envs.iter().map(|r| task.score(c, r)).sum::<f64>() / envs.len() as f64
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

/// Evolve `template` at `level` for `budget` creatures, each raced on every
/// one of `envs`; returns the best creature and its fitness.
pub fn evolve(template: &Creature3, envs: &[Rules], level: Level, task: Task, budget: usize, seed: u64, report: impl FnMut(&Progress)) -> (Creature3, f64) {
    let mut rand = Random { seed, count: 0 };
    match level {
        Level::Structure => evolve_structure(template, envs, task, budget, &mut rand, report),
        _ => evolve_genes(template, envs, level, task, budget, &mut rand, report),
    }
}

fn evolve_genes(template: &Creature3, envs: &[Rules], level: Level, task: Task, budget: usize, rand: &mut Random, mut report: impl FnMut(&Progress)) -> (Creature3, f64) {
    let rules = &envs[0];
    let start = encode(template, rules, level);
    let dim = start.len();
    let (pop_size, elite) = (32, 4);
    let mut pop: Vec<Vec<f64>> = vec![start];
    while pop.len() < pop_size {
        pop.push((0..dim).map(|_| rand.next()).collect());
    }
    let score = |pop: &[Vec<f64>]| -> Vec<f64> { pop.par_iter().map(|g| fitness(&decode(template, g, rules, level), envs, task)).collect() };
    let mut fit = score(&pop);
    let mut evaluations = pop.len();
    let mut generation = 0;
    loop {
        let mut order: Vec<usize> = (0..pop.len()).collect();
        order.sort_by(|&a, &b| fit[b].total_cmp(&fit[a]));
        report(&Progress { generation, evaluations, best: fit[order[0]], mean: fit.iter().sum::<f64>() / fit.len() as f64 });
        if evaluations + pop_size - elite > budget {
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
        let child_fit = score(&children);
        evaluations += children.len();
        let mut next: Vec<Vec<f64>> = order[..elite].iter().map(|&i| pop[i].clone()).collect();
        let mut next_fit: Vec<f64> = order[..elite].iter().map(|&i| fit[i]).collect();
        next.extend(children);
        next_fit.extend(child_fit);
        (pop, fit) = (next, next_fit);
        generation += 1;
    }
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

fn evolve_structure(template: &Creature3, envs: &[Rules], task: Task, budget: usize, rand: &mut Random, mut report: impl FnMut(&Progress)) -> (Creature3, f64) {
    let rules = &envs[0];
    let (mu, lambda) = (8, 24);
    let mut start = template.clone();
    fit_budget(&mut start, rules);
    let mut pop: Vec<Creature3> = vec![start];
    while pop.len() < mu {
        let m = mutate_structure(&pop[0], rules, rand);
        pop.push(m);
    }
    let mut fit: Vec<f64> = pop.par_iter().map(|c| fitness(c, envs, task)).collect();
    let mut evaluations = pop.len();
    let mut generation = 0;
    loop {
        let mut order: Vec<usize> = (0..pop.len()).collect();
        order.sort_by(|&a, &b| fit[b].total_cmp(&fit[a]));
        order.truncate(mu);
        report(&Progress { generation, evaluations, best: fit[order[0]], mean: order.iter().map(|&i| fit[i]).sum::<f64>() / mu as f64 });
        if evaluations + lambda > budget {
            return (pop[order[0]].clone(), fit[order[0]]);
        }
        let parents: Vec<Creature3> = order.iter().map(|&i| pop[i].clone()).collect();
        let parent_fit: Vec<f64> = order.iter().map(|&i| fit[i]).collect();
        let children: Vec<Creature3> = (0..lambda).map(|_| mutate_structure(&parents[(rand.next() * mu as f64) as usize % mu], rules, rand)).collect();
        let child_fit: Vec<f64> = children.par_iter().map(|c| fitness(c, envs, task)).collect();
        evaluations += lambda;
        (pop, fit) = (parents.into_iter().chain(children).collect(), parent_fit.into_iter().chain(child_fit).collect());
        generation += 1;
    }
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
    fn evolution_does_not_get_worse() {
        let c = dog();
        let envs = [Rules { race_time: 3.0, ..Rules::default() }];
        let start = fitness(&c, &envs, Task::Race);
        for level in [Level::Brain, Level::Body, Level::Structure] {
            let (best, d) = evolve(&c, &envs, level, Task::Race, 64, 1, |_| {});
            // The template is in the first population and the best are kept.
            assert!(d >= start - 1e-9, "{level:?}: {d} < {start}");
            assert_eq!(d, fitness(&best, &envs, Task::Race), "{level:?}");
            assert!(best.validate(&envs[0]).is_ok(), "{level:?}");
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
}
