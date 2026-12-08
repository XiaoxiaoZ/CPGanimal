//! `arena3d`: the 3D arena. Without a command it opens the viewer on the
//! `creatures3d` folder.
//!
//! ```text
//! arena3d [view [folder]]                 race the creatures of a folder in 3D
//! arena3d race <folder> [--env-seed 4711]   how far each one goes, on the command line
//! arena3d train <creature.toml> --out <file> [--level brain|body|structure]
//!     [--budget 600] [--env-seed 4711 --trials 3] [--name ..]
//! ```

mod view;

use clap::{Parser, Subcommand};
use cpg_arena::creature::Rules;
use cpg_arena_3d::creature3::{load_folder, Creature3};
use cpg_arena_3d::sim3::{load_rules, rules3d, run_jump, run_race, run_stand, run_turn, run_upright, Upright};
use cpg_arena_3d::environment::{describe, environment};
use cpg_arena_3d::train::{evolve, with_meta, Level, Task};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(about = "CPG Arena in 3D: race and train creatures of boxes")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the viewer on a folder of creatures (default: creatures3d)
    View {
        folder: Option<PathBuf>,
        /// Start the race right away
        #[arg(long)]
        start: bool,
        /// Race on this environment (hills, slope, friction)
        #[arg(long)]
        env_seed: Option<u64>,
    },
    /// Race every creature of a folder and print how far each one went
    Race {
        folder: PathBuf,
        /// Seconds (default: the folder's race_time)
        #[arg(long)]
        time: Option<f64>,
        /// Race on this environment (hills, slope, friction) instead of the folder's track
        #[arg(long)]
        env_seed: Option<u64>,
        /// race: go far; upright: go far on the legs only; stand: stand on the legs, pushed every 2 s; jump: high; turn: around
        #[arg(long, value_enum, default_value = "race")]
        task: Task,
    },
    /// Evolve a creature for a task: how it moves (brain), also its body (body), or its body plan (structure)
    Train {
        creature: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum, default_value = "brain")]
        level: Level,
        /// Creatures to try
        #[arg(long, default_value_t = 600)]
        budget: usize,
        /// Train on environments (hills, slope, friction): this seed and the next ones; default flat ground
        #[arg(long)]
        env_seed: Option<u64>,
        /// How many environments each creature races on (with --env-seed)
        #[arg(long, default_value_t = 1)]
        trials: u64,
        /// race: go far; upright: go far on the legs only (anything else touching the ground ends it);
        /// stand: stand on the legs, pushed every 2 s, and stay put; jump: get the whole body high off the ground; turn: turn around
        #[arg(long, value_enum, default_value = "race")]
        task: Task,
        /// Name of the trained creature (default: the creature's, with "(trained)")
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Seconds of each race
        #[arg(long, default_value_t = 15.0)]
        time: f64,
    },
}

/// The `creatures3d` folder: here, next to the program, or in the source tree.
fn creatures_dir() -> PathBuf {
    let next_to_exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("creatures3d")));
    let paths: Vec<PathBuf> = [Some(PathBuf::from("creatures3d")), next_to_exe, Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d"))].into_iter().flatten().collect();
    let found = paths.iter().find(|d| d.is_dir()).unwrap_or(&paths[paths.len() - 1]);
    std::path::absolute(found).unwrap_or_else(|_| found.clone())
}

fn main() -> Result<(), String> {
    match Cli::parse().command {
        None => view(creatures_dir(), false, None),
        Some(Command::View { folder, start, env_seed }) => view(folder.unwrap_or_else(creatures_dir), start, env_seed),
        Some(Command::Race { folder, time, env_seed, task }) => {
            let mut rules = load_rules(&folder)?;
            if let Some(t) = time {
                rules.race_time = t;
            }
            if let Some(seed) = env_seed {
                rules = environment(&rules, seed);
                println!("Environment {seed}: {}", describe(&rules));
            }
            let entries = load_folder(&folder, &rules);
            let mut results: Vec<(String, f64, String)> = entries
                .par_iter()
                .filter_map(|e| e.creature.as_ref().ok())
                .map(|c| (c.name.clone(), task.score(c, &rules), if task == Task::Race { String::new() } else { outcome(c, &rules, task) }))
                .collect();
            results.sort_by(|a, b| b.1.total_cmp(&a.1));
            let unit = if task == Task::Race { " m" } else { "" };
            for (rank, (name, d, note)) in results.iter().enumerate() {
                println!("{:2}. {name:<28} {d:7.2}{unit}  {note}", rank + 1);
            }
            for e in entries.iter().filter(|e| e.creature.is_err()) {
                eprintln!("skipped {}: {}", e.path.display(), e.creature.as_ref().err().map_or(String::new(), |v| v.join("; ")));
            }
            Ok(())
        }
        Some(Command::Train { creature, out, level, budget, env_seed, trials, task, name, seed, time }) => {
            let template = Creature3::load(&creature)?;
            let rules = Rules { race_time: time, ..rules3d() };
            template.validate(&rules).map_err(|e| e.join("; "))?;
            let envs: Vec<Rules> = match env_seed {
                Some(s) => (0..trials.max(1)).map(|k| environment(&rules, s + k)).collect(),
                None => vec![rules.clone()],
            };
            for r in envs.iter().filter(|_| env_seed.is_some()) {
                println!("environment {}: {}", r.terrain_seed, describe(r));
            }
            let (mut best, d) = evolve(&template, &envs, level, task, budget, seed, |p| {
                println!("generation {:3}  creatures {:5}  best {:7.2}  mean {:7.2}", p.generation, p.evaluations, p.best, p.mean);
            });
            best.name = name.unwrap_or_else(|| format!("{} (trained)", template.name));
            let (level_name, task_name) = (format!("{level:?}").to_lowercase(), format!("{task:?}").to_lowercase());
            for r in &envs {
                println!("environment {}: {}", r.terrain_seed, outcome(&best, r, task));
            }
            with_meta(best, &format!("3d {task_name} {level_name}"), d, budget).save(&out)?;
            println!("saved {} (score {d:.2} in {time} s, on average over {} environment(s))", out.display(), envs.len());
            Ok(())
        }
    }
}

/// What happened in one try of `task`, in words.
fn outcome(c: &Creature3, rules: &Rules, task: Task) -> String {
    let up = |u: Upright| if u.fell { format!("fell after {:.1} s", u.standing) } else { "on its legs to the end".to_string() };
    match task {
        Task::Race => format!("{:.2} m", run_race(c, rules)),
        Task::Upright => {
            let u = run_upright(c, rules);
            format!("{:.2} m, {}", u.distance, up(u))
        }
        Task::Stand => {
            let u = run_stand(c, rules);
            format!("{}, {:.2} m from where it stood", up(u), u.distance)
        }
        Task::Jump => format!("jumped {:.1} cm (the whole body off the ground)", 100.0 * run_jump(c, rules)),
        Task::Turn => {
            let d = run_turn(c, rules);
            format!("turned {:.0}° to the {} ({:.2} turns)", d.abs(), if d >= 0.0 { "left" } else { "right" }, d.abs() / 360.0)
        }
    }
}

fn view(folder: PathBuf, start: bool, env_seed: Option<u64>) -> Result<(), String> {
    let mut viewer = view::Viewer::new(folder);
    if env_seed.is_some() {
        viewer.set_track(env_seed);
    }
    if start {
        viewer.start();
    }
    let options = eframe::NativeOptions { viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1280.0, 760.0]).with_title("CPG Arena 3D"), ..Default::default() };
    eframe::run_native("CPG Arena 3D", options, Box::new(|_| Ok(Box::new(viewer)))).map_err(|e| e.to_string())
}
