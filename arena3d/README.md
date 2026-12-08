# CPG Arena 3D (prototype)

The creatures of the 2D arena in 3D: boxes in [rapier3d](https://rapier.rs), the joints driven by the same CPG (Sproewitz et al. 2008), racing side by side, each in its own lane.

```
cargo run --release                                          # the viewer, on creatures3d/
cargo run --release -- view creatures3d --start --env-seed 100   # start right away, on environment 100
cargo run --release -- race creatures3d --env-seed 100      # how far each one goes, on the command line
cargo run --release -- train creatures3d/dog.toml --out creatures3d/me.toml --budget 8000
cargo run --release -- train creatures3d/dog.toml --out creatures3d/me.toml --level structure --env-seed 100 --trials 3 --budget 6000
```

In the viewer, drag to turn the camera around and scroll to zoom; the camera follows the leader. Choose the track on the left: flat (or the folder's `arena.toml`) or an environment seed.

## Hills and slopes

An environment seed (0 to 9999) gives the hills, the slope and the friction, with the formula of the 2D arena: the same seed is the same track in 2D and in 3D. The hills run across the track, so every lane has the same ground; the first metre is flat. A slope tilts gravity, as in 2D (x stays along the track); the viewer tilts the picture instead.

Creatures trained on flat ground mostly cannot climb: train on hills (`--env-seed`), on several environments at once (`--trials 3`: this seed and the next two, the fitness is the mean), and race on a seed they have never seen to check.

## Creature files

A 2D creature file loads as it is: its boxes are as deep as they are wide, and every joint goes up and down, as in 2D (so a 2D walker can now fall over sideways). A segment can also have:

| field | | default |
|---|---|---|
| `depth` | size across (m) | as `width` |
| `side` | where across its parent it is attached: −1 the left side, 0 the middle, 1 the right side | 0 |
| `splay` | turned sideways at rest (deg); 90 points it to the right | 0 |
| `axis` | what its joint does: `"pitch"` up and down, `"yaw"` side to side, `"roll"` twist | `"pitch"` |
| `mirror` | also a copy on the other side (with its children): a pair of legs | false |
| `mirror_phase` | how much later in the cycle the copy moves (deg); 180: they alternate | 180 |

Axes: x forward, y up, z to the right. See `creatures3d/dog.toml` (four legs) and `creatures3d/lizard.toml` (a body and tail bending sideways, legs sticking out).

The 3D rules are the 2D ones (sizes, angles, motor, friction), with at most 16 boxes (mirror copies included), a volume budget of 0.03 m³ instead of the area budget, and stiffer motors (stiffness 150 instead of 40: legs that hold a body up, bent, gave way under it). Still the same motor for every joint of every creature; a folder's `arena.toml` can set its own. The density is 100 kg/m³: the 2D density spread over a body 0.1 m deep.

## Tasks

The goal is the most suitable body for what an animal has to do, not only for running. `--task` (for `train` and `race`) says what that is; a new task needs only a score, the creature files, the physics and the evolution stay:

- `race` (default): go forward as far as possible.
- `upright`: go forward on the legs. Legs are the pairs of limbs (`mirror`) and what hangs off them; when anything else (body, tail, head) touches the ground, it has fallen and the try ends. Score: a point per second standing, plus the distance in the share of the race it stood, minus 2 for a fall. Standing still beats a dash and a fall, and walking upright beats both.
- `stand`: stand on the legs while being pushed every 2 s (as hard as 0.4 m/s for the whole creature), each time from another side. Score: a point per second standing, minus the metres it was pushed (or walked) away, minus 2 for a fall.

- `jump`: get the whole body off the ground: the score is the most the creature's lowest point got above the ground (cm), so throwing up a limb does not count. `jumper.toml` (body level, from dog) jumps 36 cm.
- `turn`: turn around on the legs, either way (degrees, whole turns counted); it ends when anything but a leg touches the ground. `spinner.toml` (brain level, from dog) turns about 4 times in 15 s.

Physics glitches: evolution finds them at once (the first jumper "jumped" 1550 m). A part faster than 10 m/s or spinning faster than 50 rad/s counts as broken physics in every task, and in `jump` the whole body may not be thrown up harder than 6 g (animals take off with 3 to 5 g). These guards also caught the first Sprinter and Mutant, which were retrained.

## Two legs: the T. rex challenge

`trex.toml` is a two-legged template: a level body, the tail behind as a counterweight, the head in front, and legs (thigh, shin, foot) as a mirrored pair, with the ankle under the hip and the foot under the centre of mass. Untrained it falls on its face within a second.

- `rex.toml`: only its movement evolved (`--level brain --task upright`, 12000 tries): it walks on its two legs, the body level and the tail out, 12.5 m in 15 s and 35 m in 40 s without falling. It cannot stand being pushed (it falls after the first push), and the random hills, higher than its legs, are too much for it.
- `rex-stander.toml`: the same body, its movement evolved to stand while pushed (`--task stand`): it takes three pushes and falls at the fourth.
- `stander.toml`: body and movement evolved together to stand while pushed (`--level body --task stand`): it is no T. rex any more. A short tail, a low body, wide shins and long feet spread apart: a low, wide base. It stands 40 s and 19 pushes, and ends 3 cm from where it started.

What evolution finds is what the task asks for: run, and the legs get long; be pushed and stay up, and the body gets low and its feet wide. And with the body free, it finds every way round a rule: the first upright run, at the body level, turned the legs into a wide stance on long skis, which is why `rex.toml` kept its shape (brain level).

## The CPG in 3D

In 2D each oscillator is coupled to its neighbours in the file's order (a chain). In 3D the oscillators are coupled along the body (`cpg3.rs`): each joint with

- the joint above it on the same limb,
- its mirror twin on the other side (so a pair of legs keeps `mirror_phase` between them),
- the next joint on the same parent (for example the front and the back leg on the torso).

Every coupling keeps the phase difference written in the file, so the whole body keeps one gait. The oscillators start at their phases (with no amplitude yet, so the gait fades in): a pair exactly half a cycle apart, started in step, would otherwise stay in step for ever.

## Training

`train --level` chooses what evolves, as the levels of the 2D arena:

- `brain` (default): how the body moves: the frequency, every joint's amplitude, offset and phase, and the phase between the two legs of each pair.
- `body`: also every segment's length, width and depth, where it is attached (along and across its parent), its rest angle, splay and joint axis. The number of segments stays.
- `structure`: the body plan: segments are added and removed, paired and unpaired, and all of the above mutates. A (μ + λ) evolution strategy (8 parents, 24 children) on whole creatures.

A body over the volume budget is shrunk to fit; one that breaks the rules otherwise scores −1000. `brain` and `body` use a small GA (32 creatures, the 4 best kept, tournaments, crossover, mutation). A 15 s race takes a few milliseconds: 8000 races take about half a minute.

The trained examples (with the 3D motors):

| | from | trained | 15 s |
|---|---|---|---|
| `trotter.toml` | dog | brain, flat, 8000 | 18 m on flat ground |
| `sprinter.toml` | lizard | brain, flat, 8000 | 24 m on flat ground |
| `hill-dog.toml` | dog | body, environments 100–102, 6000 | 21 m on those hills, 17 m on environment 555 (unseen) |
| `mutant.toml` | dog | structure, environments 100–102, 6000 | 15 m on those hills |

Trained on flat ground, Trotter and Sprinter barely move on the hills of environment 555; Hill Dog, which trained on other hills, goes 17 m there. See "Two legs" above for `rex.toml`, `rex-stander.toml` and `stander.toml`.
