//! The CPG of the 2D arena (Sproewitz et al. 2008), coupled along the body
//! instead of along a chain: each oscillator is coupled to the ones listed in
//! [`crate::creature3::Creature3::couplings`] (the joint above it on its limb,
//! its mirror twin, the next limb on the same parent).
//!
//! ```text
//! dψ_i/dt = 2πf + Σ_j w r_j sin(ψ_j − ψ_i − φ_ij)      j: the neighbours of i
//! d²r_i/dt² = a (a/4 (R_i − r_i) − dr_i/dt)
//! d²x_i/dt² = a (a/4 (X_i − x_i) − dx_i/dt)
//! θ_i = x_i + r_i cos(ψ_i)
//! ```

use cpg_arena::cpg::{JointCmd, OscParams, GAIN};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, Default)]
struct State {
    psi: f64,
    r: f64,
    dr: f64,
    x: f64,
    dx: f64,
}

#[derive(Clone, Debug)]
pub struct Cpg3 {
    frequency: f64,
    coupling: f64,
    params: Vec<OscParams>,
    neighbours: Vec<Vec<usize>>,
    state: Vec<State>,
}

impl Cpg3 {
    /// The oscillators start at rest (no amplitude), so the gait fades in, and
    /// at their phases: a pair exactly half a cycle apart, started in step,
    /// would stay in step (it sits on the unstable balance of the coupling).
    pub fn new(frequency: f64, coupling: f64, params: Vec<OscParams>, pairs: &[(usize, usize)]) -> Self {
        let mut neighbours = vec![Vec::new(); params.len()];
        for &(a, b) in pairs {
            if a < params.len() && b < params.len() && a != b {
                neighbours[a].push(b);
                neighbours[b].push(a);
            }
        }
        let state = params.iter().map(|p| State { psi: p.phase, ..State::default() }).collect();
        Self { frequency, coupling, params, neighbours, state }
    }

    fn dpsi(&self, s: &[State], i: usize) -> f64 {
        let mut d = TAU * self.frequency;
        for &j in &self.neighbours[i] {
            let lag = self.params[j].phase - self.params[i].phase;
            d += self.coupling * s[j].r * (s[j].psi - s[i].psi - lag).sin();
        }
        d
    }

    fn derivative(&self, s: &[State]) -> Vec<State> {
        (0..s.len())
            .map(|i| {
                let p = &self.params[i];
                State {
                    psi: self.dpsi(s, i),
                    r: s[i].dr,
                    dr: GAIN * (GAIN / 4.0 * (p.amplitude - s[i].r) - s[i].dr),
                    x: s[i].dx,
                    dx: GAIN * (GAIN / 4.0 * (p.offset - s[i].x) - s[i].dx),
                }
            })
            .collect()
    }

    /// Advance by `dt` with classic RK4.
    pub fn step(&mut self, dt: f64) {
        if self.state.is_empty() {
            return;
        }
        let add = |a: &[State], k: &[State], h: f64| -> Vec<State> {
            a.iter().zip(k).map(|(a, k)| State { psi: a.psi + h * k.psi, r: a.r + h * k.r, dr: a.dr + h * k.dr, x: a.x + h * k.x, dx: a.dx + h * k.dx }).collect()
        };
        let s0 = self.state.clone();
        let k1 = self.derivative(&s0);
        let k2 = self.derivative(&add(&s0, &k1, dt / 2.0));
        let k3 = self.derivative(&add(&s0, &k2, dt / 2.0));
        let k4 = self.derivative(&add(&s0, &k3, dt));
        for (i, s) in self.state.iter_mut().enumerate() {
            let c = |a: f64, b: f64, c: f64, d: f64| dt / 6.0 * (a + 2.0 * b + 2.0 * c + d);
            s.psi += c(k1[i].psi, k2[i].psi, k3[i].psi, k4[i].psi);
            s.r += c(k1[i].r, k2[i].r, k3[i].r, k4[i].r);
            s.dr += c(k1[i].dr, k2[i].dr, k3[i].dr, k4[i].dr);
            s.x += c(k1[i].x, k2[i].x, k3[i].x, k4[i].x);
            s.dx += c(k1[i].dx, k2[i].dx, k3[i].dx, k4[i].dx);
        }
    }

    /// Joint angle θ_i and its time derivative.
    pub fn output(&self, i: usize) -> JointCmd {
        let s = &self.state[i];
        let dpsi = self.dpsi(&self.state, i);
        JointCmd { angle: s.x + s.r * s.psi.cos(), velocity: s.dx + s.dr * s.psi.cos() - s.r * s.psi.sin() * dpsi }
    }

    pub fn phase(&self, i: usize) -> f64 {
        self.state[i].psi
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creature3::Creature3;
    use std::f64::consts::PI;
    use std::path::Path;

    fn wrap(a: f64) -> f64 {
        (a + PI).rem_euclid(TAU) - PI
    }

    #[test]
    fn a_dog_locks_its_legs_to_the_phases_in_its_file() {
        let c = Creature3::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("creatures3d/dog.toml")).unwrap();
        let parts = c.parts();
        let pairs = Creature3::couplings(&parts);
        // Every joint is reached from the first one: one network, no loose legs.
        let n = parts.len() - 1;
        let mut seen = vec![false; n];
        let mut todo = vec![0];
        while let Some(j) = todo.pop() {
            if !std::mem::replace(&mut seen[j], true) {
                todo.extend(pairs.iter().filter_map(|&(a, b)| if a == j { Some(b) } else if b == j { Some(a) } else { None }));
            }
        }
        assert!(seen.iter().all(|&s| s), "{pairs:?}");
        // Twins are coupled directly.
        for (i, p) in parts.iter().enumerate().filter(|(_, p)| p.mirrored) {
            assert!(pairs.iter().any(|&(a, b)| b == i - 1 && parts[a + 1].segment == p.segment), "part {i}: {pairs:?}");
        }
        let wanted: Vec<f64> = parts[1..].iter().map(|p| (c.segments[p.segment].phase + p.phase_shift).to_radians()).collect();
        let params = wanted.iter().map(|&phase| OscParams { amplitude: 0.4, offset: 0.0, phase }).collect();
        let mut cpg = Cpg3::new(c.brain.frequency, c.brain.coupling, params, &pairs);
        // Knocked off their phases (by up to a third of a cycle), the coupling brings them back.
        for (i, s) in cpg.state.iter_mut().enumerate() {
            s.psi += 2.0 * (i as f64 * 1.7).sin();
        }
        for _ in 0..3000 {
            cpg.step(0.01);
        }
        for j in 1..n {
            let got = wrap(cpg.phase(j) - cpg.phase(0));
            assert!((got - wrap(wanted[j] - wanted[0])).abs() < 1e-3, "joint {j}: {got}");
        }
    }
}
