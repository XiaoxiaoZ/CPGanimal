//! `arena3d`: the 3D arena. Without a command it opens the viewer on the
//! `creatures3d` folder.
//!
//! ```text
//! arena3d [view [folder]]                 race the creatures of a folder in 3D
//! arena3d race <folder> [--env-seed 4711]   how far each one goes, on the command line
//! arena3d auto <creature.toml|robot.urdf> [--task race] [--effort quick|normal|long]
//!     train it with no knobs to turn; saved next to it as <name>-<task>.toml
//! arena3d train <creature.toml> --out <file> [--level brain|body|structure]
//!     [--budget 600] [--env-seed 4711 --trials 3] [--starts 4] [--name ..]
//! arena3d urdf export <creature.toml> --out robot.urdf   a creature as a URDF (and robot.toml)
//! arena3d urdf import <robot.urdf> [--out robot.toml]    what a URDF is, and a creature file for it
//! ```

mod design;
mod view;

use clap::{Parser, Subcommand};
use cpg_arena::creature::Rules;
use cpg_arena_3d::creature3::{load_folder, Creature3};
use cpg_arena_3d::sim3::{load_rules, rules3d, run_draw, run_jump, run_race, run_stand, run_turn, run_upright, Start, Upright};
use cpg_arena_3d::environment::{describe, environment};
use cpg_arena_3d::train::{auto_train, evolve, trained_name, trained_path, trials, with_meta, Effort, Level, Limit, Task, Tries};
use cpg_arena_3d::urdf::export;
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
        /// Open this animal's file in the design view
        #[arg(long)]
        design: Option<PathBuf>,
        /// In the design view, show this segment
        #[arg(long, requires = "design")]
        select: Option<usize>,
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
        /// From how many starts each creature tries every environment (the exact one, and others a little off)
        #[arg(long, default_value_t = 1)]
        starts: usize,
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
    /// Train a creature (or a URDF robot) with no knobs to turn: its movement,
    /// then its body, each checked from new starts; saved next to it
    Auto {
        creature: PathBuf,
        #[arg(long, value_enum, default_value = "race")]
        task: Task,
        /// quick: a minute; normal: five minutes; long: a quarter of an hour
        #[arg(long, value_enum, default_value = "normal")]
        effort: Effort,
        /// Train this many seconds instead
        #[arg(long)]
        seconds: Option<f64>,
        /// How far it may change: brain (movement only), body (also its sizes), structure (also its body plan); a URDF robot: movement only
        #[arg(long, value_enum, default_value = "body")]
        level: Level,
        /// Train on environments (hills, slope, friction): this seed and the next ones; default the folder's track
        #[arg(long)]
        env_seed: Option<u64>,
        #[arg(long, default_value_t = 1)]
        trials: u64,
        /// Where to save it (default: next to it, <name>-<task>.toml)
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// URDF robots: a creature out as a URDF, or a URDF in as a creature
    Urdf {
        #[command(subcommand)]
        action: UrdfAction,
    },
}

#[derive(Subcommand)]
enum UrdfAction {
    /// Write a creature of boxes as a URDF (a link per box, a joint per joint)
    /// and, next to it, a creature file that drives it the same way
    Export {
        creature: PathBuf,
        /// The URDF to write (robot.urdf; the creature file is robot.toml)
        #[arg(long)]
        out: PathBuf,
    },
    /// Read a URDF, say what was found (bodies, joints, pairs, legs), and
    /// write a creature file that drives it, every joint listed to edit
    Import {
        urdf: PathBuf,
        /// The creature file to write (default: only describe)
        #[arg(long)]
        out: Option<PathBuf>,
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
        None => view(creatures_dir(), false, None, None, None),
        Some(Command::View { folder, start, env_seed, design, select }) => view(folder.unwrap_or_else(creatures_dir), start, env_seed, design, select),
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
                .map(|c| (c.name.clone(), task.score(c, &rules, Start::EXACT), if task == Task::Race { String::new() } else { outcome(c, &rules, task) }))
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
        Some(Command::Auto { creature, task, effort, seconds, level, env_seed, trials, out, seed }) => {
            let template = Creature3::load(&creature)?;
            let dir = creature.parent().map_or(PathBuf::from("."), Path::to_path_buf);
            let rules = load_rules(&dir).unwrap_or_else(|_| rules3d());
            template.validate(&rules).map_err(|e| e.join("; "))?;
            let envs: Vec<Rules> = match env_seed {
                Some(s) => (0..trials.max(1)).map(|k| environment(&rules, s + k)).collect(),
                None => vec![rules.clone()],
            };
            let unit = task.unit();
            let mut last = (usize::MAX, 0);
            let result = auto_train(&template, &envs, task, level, Limit::Seconds(seconds.unwrap_or(effort.seconds())), seed, |s| {
                let tenth = (s.done() * 10.0) as usize;
                if (s.stage, tenth) != last {
                    last = (s.stage, tenth);
                    println!("{:3.0}%  stage {}/{}: {}  best so far {:.2} {unit}", 100.0 * s.done(), s.stage + 1, s.stages, s.what, s.best);
                }
                true
            });
            println!("before training: {:.2} {unit} on average from new starts, {:.2} {unit} at worst", result.before.mean, result.before.worst);
            for s in &result.stages {
                println!("after {:<26} {:.2} {unit} on average, {:.2} {unit} at worst{}", format!("{} ({}):", s.what, s.how), s.check.mean, s.check.worst, if s.kept { "  (kept)" } else { "" });
            }
            let out = out.unwrap_or_else(|| trained_path(&creature, task));
            let mut best = result.creature;
            best.name = trained_name(&template.name, task);
            with_meta(best, &format!("3d {} auto {}", task.name(), effort.name()), result.check.mean, result.evaluations).save(&out)?;
            println!("saved {}", out.display());
            Ok(())
        }
        Some(Command::Train { creature, out, level, budget, env_seed, trials: count, starts, task, name, seed, time }) => {
            let template = Creature3::load(&creature)?;
            let rules = Rules { race_time: time, ..rules3d() };
            template.validate(&rules).map_err(|e| e.join("; "))?;
            if template.robot.is_some() && level != Level::Brain {
                return Err(format!("{} is a URDF robot: its body is its file, so it trains at the brain level only", creature.display()));
            }
            let envs: Vec<Rules> = match env_seed {
                Some(s) => (0..count.max(1)).map(|k| environment(&rules, s + k)).collect(),
                None => vec![rules.clone()],
            };
            for r in envs.iter().filter(|_| env_seed.is_some()) {
                println!("environment {}: {}", r.terrain_seed, describe(r));
            }
            let (mut best, d) = evolve(&template, &Tries::Fixed(trials(&envs, starts, seed)), level, task, budget, seed, |p| {
                println!("generation {:3}  creatures {:5}  best {:7.2}  mean {:7.2}", p.generation, p.evaluations, p.best, p.mean);
                true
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
        Some(Command::Urdf { action: UrdfAction::Export { creature, out } }) => {
            let c = Creature3::load(&creature)?;
            let (xml, joints) = export(&c, &rules3d())?;
            let toml = out.with_extension("toml");
            let same = |a: &Path, b: &Path| std::path::absolute(a).ok() == std::path::absolute(b).ok();
            if same(&toml, &creature) || same(&out, &creature) {
                return Err(format!("{} would overwrite the creature: choose another --out", out.display()));
            }
            if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            std::fs::write(&out, xml).map_err(|e| format!("{}: {e}", out.display()))?;
            // The creature file that drives it: read the URDF back, so the file names it as it is.
            let mut robot = Creature3::from_urdf(&out)?;
            (robot.name, robot.author, robot.color, robot.brain, robot.joints) = (c.name.clone(), c.author.clone(), c.color, c.brain.clone(), joints);
            robot.save(&toml)?;
            println!("wrote {} ({} links, {} joints) and {}, which drives it", out.display(), c.body_count(), c.body_count() - 1, toml.display());
            Ok(())
        }
        Some(Command::Urdf { action: UrdfAction::Import { urdf, out } }) => {
            let mut c = Creature3::from_urdf(&urdf)?;
            let robot = c.robot.clone().ok_or("no robot")?;
            for line in robot.describe() {
                println!("{line}");
            }
            if let Some(out) = out {
                // Every joint listed, so the file says what to edit.
                c.joints = (0..robot.joints.len()).map(|k| (robot.joints[k].name.clone(), robot.brain_of(k, &c.joints))).collect();
                c.save(&out)?;
                println!("wrote {}: every joint moving by default; edit [joint.<name>] or train it (--level brain)", out.display());
            }
            Ok(())
        }
    }
}

/// What happened in one try of `task`, in words.
fn outcome(c: &Creature3, rules: &Rules, task: Task) -> String {
    let up = |u: Upright| if u.fell { format!("fell after {:.1} s", u.standing) } else { "on its legs to the end".to_string() };
    match task {
        Task::Race => format!("{:.2} m", run_race(c, rules, Start::EXACT)),
        Task::Upright => {
            let u = run_upright(c, rules, Start::EXACT);
            format!("{:.2} m, {}", u.distance, up(u))
        }
        Task::Stand => {
            let u = run_stand(c, rules, Start::EXACT);
            format!("{}, {:.2} m from where it stood", up(u), u.distance)
        }
        Task::Jump => format!("jumped {:.1} cm (the whole body off the ground)", 100.0 * run_jump(c, rules, Start::EXACT)),
        Task::Turn => {
            let d = run_turn(c, rules, Start::EXACT);
            format!("turned {:.0}° to the {} ({:.2} turns)", d.abs(), if d >= 0.0 { "left" } else { "right" }, d.abs() / 360.0)
        }
        Task::Draw => format!("drew {:.2} circles with its tip", run_draw(c, rules, Start::EXACT)),
    }
}

/// Started by a double-click, the program has a console window of its own:
/// let it go, so that closing it does not close the arena. From a terminal
/// (which shares its console), keep it.
#[cfg(windows)]
fn let_go_of_own_console() {
    extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut list = [0u32; 2];
    // SAFETY: plain Win32 calls with a buffer of the length given.
    unsafe {
        if GetConsoleProcessList(list.as_mut_ptr(), 2) == 1 {
            FreeConsole();
        }
    }
}

#[cfg(not(windows))]
fn let_go_of_own_console() {}

fn view(folder: PathBuf, start: bool, env_seed: Option<u64>, design: Option<PathBuf>, select: Option<usize>) -> Result<(), String> {
    let_go_of_own_console();
    let mut viewer = view::Viewer::new(folder);
    if env_seed.is_some() {
        viewer.set_track(env_seed);
    }
    if start {
        viewer.start();
    }
    if let Some(file) = design {
        viewer.design(&file, select);
    }
    let options = eframe::NativeOptions { viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1280.0, 760.0]).with_title("CPG Arena 3D"), ..Default::default() };
    eframe::run_native("CPG Arena 3D", options, Box::new(|_| Ok(Box::new(viewer)))).map_err(|e| e.to_string())
}
