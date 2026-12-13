# CPG Arena 3D (prototype)

The creatures of the 2D arena in 3D: boxes in [rapier3d](https://rapier.rs), the joints driven by the same CPG (Sproewitz et al. 2008), racing side by side, each in its own lane.

```
cargo run --release                                          # the viewer, on creatures3d/ (with its Train button)
cargo run --release -- view creatures3d --design creatures3d/dog.toml --select 2   # the design view: the file and the shape, one to one
cargo run --release -- auto creatures3d/dog.toml --effort quick   # train with no knobs to turn: saved as dog-race.toml
cargo run --release -- auto creatures3d/robot-arm.toml --task draw --level brain --effort quick   # a robot arm drawing circles
cargo run --release -- view creatures3d --start --env-seed 100   # start right away, on environment 100
cargo run --release -- race creatures3d --env-seed 100      # how far each one goes, on the command line
cargo run --release -- train creatures3d/dog.toml --out creatures3d/me.toml --budget 8000
cargo run --release -- train creatures3d/dog.toml --out creatures3d/me.toml --level structure --env-seed 100 --trials 3 --budget 6000
cargo run --release -- urdf import creatures3d/robot-dog.urdf --out creatures3d/my-robot.toml   # what a URDF is, and a file to drive it
cargo run --release -- train creatures3d/robot-dog.urdf --out creatures3d/robot-me.toml --budget 6000
cargo run --release -- urdf export creatures3d/trotter.toml --out robots/trotter.urdf        # a creature as a URDF, and robots/trotter.toml to drive it
```

The viewer has two views, switched at the top: **Race** (race the animals, score them by distance or by the circles their tip draws, and train them with a button) and **Design** (an animal's file and its shape side by side). In Race, drag to turn the camera around and scroll to zoom; the camera follows the leader. Choose the track on the left: flat (or the folder's `arena.toml`) or an environment seed.

An animal is one file, `.toml`: its body (the segments) and its movement (the brain) together, trained or not. To hand one in, or to race it in another folder, copy that one file.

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

A body need not be symmetric: a segment without `mirror` is built once, where `side` puts it. `creatures3d/tripod.toml` has three legs and nothing mirrored (trained a minute from 0.1 m to 13.5 m: `tripod-race.toml`); `creatures3d/fiddler-crab.toml` mixes both, a big claw on the right, a small one on the left and two mirrored pairs of legs (from 0.8 m to 11.8 m: `fiddler-crab-race.toml`).

`fixed = true` (at the top of a file) fixes segment 0 to the ground: a robot arm's base. See below.

## The design view

**✏ Design** shows an animal's file and its shape at rest side by side, one to one: each `[[segment]]` is one part, a box and the joint that holds it to its parent. Click a part: its lines in the file are lit (the comments above it too), the part is yellow, the part it hangs off blue, its joint a red dot and the line its joint turns around red. Put the cursor in a segment: the same, the other way. On the right, what every field of the segment does, in three groups: the part (its box: `length`, `width`, `depth`), its joint (`parent`, `attach`, `side`, `angle`, `splay`, `axis`) and its movement (`amplitude`, `offset`, `phase`, `mirror`, `mirror_phase`). Change a number: the picture follows; a number out of the rules shows in red. **Save**, or **Save as…** a new file, and it is in the folder to race and train. A mirror copy is numbered like its segment with a `'` (`2'`). It teaches how a robot's body is described as links and joints, the way a robot description (URDF) does, in the arena's own format.

## Robot arms

The same file, the same CPG and the same training make a robot arm: `fixed = true` and a chain of segments. `creatures3d/robot-arm.toml`: a base, a column that twists (`axis = "roll"`), an upper arm, a forearm and a hand. Its tip is the far end of its last part (for every creature: the last segment's far end).

The task `draw`: draw circles with the tip, 10 cm in radius, around where the tip starts, upright and across the arm (as on a wall in front of it). Each bit counts by how near the circle the tip is, and at most a circle a second counts (the first trained arm drew small circles 3 times a second, its fastest beat: shaking, not drawing). Trained a minute (`--level brain`), the arm went from 0.4 circles to 13.8 of the 15 possible (`robot-arm-draw.toml`): its circles 9.1 to 10.4 cm in radius, the tip within 2 mm of their plane. A rhythm is what a CPG makes, so rhythmic work suits it: wiping, polishing, stirring.

Every task is for every creature, and in Race every creature is scored the same way: by distance, or by the circles its tip draws (choose **Score** on the left). An arm does not go forward; a walking animal's tip leaves its circle behind.

## URDF robots

A robot described in URDF (the Unified Robot Description Format of ROS) races and trains like a creature, and a creature of boxes can be written out as a URDF: one link per box (mirror copies included), one joint per joint.

**In.** A `.urdf` file in a creature folder is a creature of its own, every joint moving by default (15°, a pair's second joint half a cycle after the first). To say how it moves, a creature file names the URDF instead of having segments, with a table per joint (deg, or cm for a prismatic joint):

```toml
name = "Robot Trotter"
urdf = "robot-dog.urdf"          # from this file's folder

[brain]
frequency = 2.75
coupling = 4.0

[joint.front_left_hip]
amplitude = 9.6
offset = 42.0
phase = -164.8
```

A joint not in the table moves by default. A folder lists a URDF on its own only when no creature file there drives it. `urdf import robot.urdf` says what was found and, with `--out`, writes such a file with every joint listed. `train` works on the URDF or on its creature file, at the `brain` level only: a robot's body is its file.

What is read:

- links with `box`, `cylinder`, `sphere` and `mesh` shapes (STL, binary or text, and OBJ, as their convex hull; `package://`, `file://` and relative paths); the `<collision>` shapes, else the `<visual>` ones;
- masses from `<inertial>` (spread over a link's shapes by volume); a link with no mass gets the arena's density;
- `revolute`, `continuous` (no limits) and `prismatic` joints, with their limits; `fixed` joints merge their links into one body; a `world` link the robot is bolted to is left out (here every robot is free); `floating` and `planar` joints are refused;
- the motor of a joint: the arena's (stiffness 150, damping 2), made as much stronger as its `<limit effort>` is above the arena's 5 N·m.

Pairs: two joints at mirror-image places across the robot's middle (y and −y in its root link, z up as in every URDF), on the same body or on a pair, are a pair of legs. Their oscillators are coupled as a creature's twins are, training moves them as mirror images (one gene for both, and one for the phase between them), and what hangs off them is a leg for `upright`, `stand` and `turn`. Neighbouring joints are coupled as in a creature. `urdf import` lists the pairs it found.

A robot is not held to the class rules (sizes, volume, the one motor): it is what its file says. `robot-dog.urdf` is an example written by hand (a box body, cylinder legs, ball feet, 3 kg); `robot-trotter.toml` drives it, trained at the brain level (6000 tries): 25.5 m in 15 s on flat ground, ahead of the box Trotter.

**Out.** `urdf export creature.toml --out robot.urdf` writes the creature as a URDF and, next to it, `robot.toml`, which drives it the same way. Every box is a link named after its segment (`segment3`, `segment3_mirror` for its copy, `body` for the torso), every joint a revolute joint `joint_<link>` with the arena's limits and motor as its effort. Read back, it is the same creature: the same boxes in the same places, the same masses, joints, motors and oscillators, and in the air the two move alike to a micrometre. On the ground they part a little: the numbers go through a turned frame (URDF is z up) and come back rounded, and walking creatures are chaotic. The trained Trotter shows how much: the same creature 2 µm longer runs 17 m or trips the glitch guard (below), depending on the micrometre, and its URDF copy, identical for 4 s, trips it at 5 s.

There is no 3D design window yet; this one-to-one mapping is what it would build on: a creature file and a URDF are two ways of writing the same body.

## Tasks

The goal is the most suitable body for what an animal has to do, not only for running. `--task` (for `train` and `race`) says what that is; a new task needs only a score, the creature files, the physics and the evolution stay:

- `race` (default): go forward as far as possible.
- `upright`: go forward on the legs. Legs are the pairs of limbs (`mirror`) and what hangs off them; when anything else (body, tail, head) touches the ground, it has fallen and the try ends. Score: a point per second standing, plus the distance in the share of the race it stood, minus 2 for a fall. Standing still beats a dash and a fall, and walking upright beats both.
- `stand`: stand on the legs while being pushed every 2 s (as hard as 0.4 m/s for the whole creature), each time from another side. Score: a point per second standing, minus the metres it was pushed (or walked) away, minus 2 for a fall.

- `jump`: get the whole body off the ground: the score is the most the creature's lowest point got above the ground (cm), so throwing up a limb does not count. `jumper.toml` (body level, from dog) jumps 36 cm.
- `turn`: turn around on the legs, either way (degrees, whole turns counted); it ends when anything but a leg touches the ground. `spinner.toml` (brain level, from dog) turns about 4 times in 15 s.
- `draw`: draw circles with the tip (the far end of the last part): for a robot arm, see Robot arms above. `robot-arm-draw.toml` draws 13.8 in 15 s.

Physics glitches: evolution finds them at once (the first jumper "jumped" 1550 m). In every task, the try ends as broken physics when a part goes faster than 25 m/s or spins faster than 150 rad/s, or the whole creature goes faster than 6 m/s; in `jump` the whole body may not be thrown up harder than 6 g either (animals take off with 3 to 5 g). Legs swing at up to 11 m/s and 66 rad/s, the fastest gaits move the body at 3 m/s, and a glitch throws parts at hundreds of m/s and thousands of rad/s. (The first guards, 10 m/s and 50 rad/s for a part, were too close to the legs: light legs swinging hard tripped them.)

## Automatic training

`auto` and the viewer's **Train** button train a creature with no knobs to turn: what students use (see `STUDENTS.md`).

- **Stages**: its movement first (`brain`), then its body sizes (`body`, the default), then its body plan (`structure`), each starting from the best so far and sharing the time. A URDF robot trains its movement only.
- **Time, not tries**: `--effort quick` is a minute, `normal` five, `long` fifteen (or `--seconds`): a slower computer tries fewer creatures in the same time.
- **New starts every generation**: each creature is tried from 2 starts, new ones every generation, so evolution cannot learn a few starts by heart: one as a race in the viewer starts (in some lane up to 6 m across, straight, as low as it can start), one a little off (moved up to 1.5 m across, up to 3 cm higher, turned up to 10°). Trained from 4 fixed starts, Robot Bug went 15.8 m from them and 3.5 m on average from new ones (−6.6 m at worst). And the race-like starts matter: as low as it can start, a creature is right at the distance where the physics sees a contact, and a Robot Dog trained mostly a little higher went past 10 m from 31 lanes of 32 one centimetre up, and from 9 as the viewer starts it.
- **CMA-ES** for movement and body: a cloud of creatures around the current one that moves towards the better ones and learns which way to spread. The GA of `train` starts from random creatures and is too much luck: four quick runs of it on Robot Dog, differing only in their seed, gave 4.4, 1.4, 2.1 m and a glitch. (`structure` keeps its evolution strategy.)
- **Checked**: after every stage the best is tried from 8 starts it never trained on, and kept only if it does better there (the mean and the worst count alike).
- Saved next to the animal as `<name>-<task>.toml` (trained again, the same file); the viewer races it against the one it came from.

Trained automatically on this computer (16 threads), checked from the 8 starts training never uses (mean, worst):

| | time | before | after |
|---|---|---|---|
| Robot Bug (`robot-bug.urdf`) | 1 min | −0.1 m | 13.2 m, 11.2 m at worst |
| Robot Bug | 5 min | −0.1 m | 17.4 m, 16.3 m at worst (`robot-bug-race.toml`) |
| Robot Dog (`robot-dog.urdf`) | 1 min | −12.7 m (one start blows up) | 4.0 m, 1.9 m at worst |
| Robot Dog | 5 min | −12.8 m | 4.5 m, 2.4 m at worst |
| Dog (boxes), movement then body | 1 min | 0.2 m | 5.4 m, 0.9 m at worst |

From the starts of a race in the viewer (32 lanes, 6 m either side): `robot-bug-race.toml` goes past 10 m in all 32 (17.8 m on average), `robot-trotter.toml` in 31 (24.6 m). Robot Dog is hard to train: about one in twelve random movements blows it up (its light shins thrown at hundreds of m/s; Robot Bug and the box dog: none in 96), and the fast gaits found for it, by both methods, stumble from many starts. Students do better starting from Robot Bug.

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
