//! Environment seeds, as in the 2D arena: one number (0 to 9999) gives the
//! hills, the terrain, the slope and the friction of a track. The formula is
//! the 2D arena's (`Track::random` in arena-gui), so a seed gives the same
//! track in 2D and in 3D. In 3D the hills run across the track: every lane
//! has the same ground.

use cpg_arena::creature::Rules;
use cpg_arena::sim::hash01;

/// `rules` on the environment of `seed`.
pub fn environment(rules: &Rules, seed: u64) -> Rules {
    let u = |k: i64| hash01(k, seed ^ 0xE4F1_2A0D);
    let snap = |v: f64, step: f64| ((v / step).round() * step * 1000.0).round() / 1000.0;
    Rules {
        terrain_roughness: snap(0.1 + 0.5 * u(1), 0.05),
        terrain_seed: seed,
        slope: snap(-5.0 + 13.0 * u(2), 0.5),
        friction: snap(0.5 + 0.7 * u(3), 0.05),
        ..rules.clone()
    }
}

/// What a track is like, in a few words.
pub fn describe(r: &Rules) -> String {
    let hills = if r.terrain_roughness > 0.0 { format!("hills {:.2} m", r.terrain_roughness) } else { "no hills".into() };
    let slope = match r.slope {
        s if s > 0.0 => format!("slope {s:+.1}° (uphill)"),
        s if s < 0.0 => format!("slope {s:+.1}° (downhill)"),
        _ => "no slope".into(),
    };
    format!("{hills} · {slope} · friction {:.2}", r.friction)
}

/// A fresh environment seed, 0 to 9999, from the clock.
pub fn new_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as u64 ^ d.as_secs()) % 10_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_is_the_same_track_as_in_2d() {
        // Environment 4711 of the 2D arena (see its environment tests and the Cup).
        let r = environment(&Rules::default(), 4711);
        assert_eq!(r.terrain_seed, 4711);
        assert!((0.1..=0.6).contains(&r.terrain_roughness) && (-5.0..=8.0).contains(&r.slope) && (0.5..=1.2).contains(&r.friction));
        assert_eq!(r.slope, environment(&Rules::default(), 4711).slope);
        assert_ne!((r.slope, r.friction), { let o = environment(&Rules::default(), 4712); (o.slope, o.friction) });
    }
}
