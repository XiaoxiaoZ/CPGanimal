# CPG Arena 3D: design an animal, train it, race it

Double-click `arena3d.exe`. Nothing else to install.

- `creatures3d/`: your folder. Animals to start from: `dog.toml`,
  `lizard.toml`, `trex.toml`, `worm.toml`, `tripod.toml` (lopsided: three
  legs, nothing mirrored), `fiddler-crab.toml` (both: one big claw and one
  small, and pairs of legs), and a robot arm, `robot-arm.toml`.
- `trained-examples/`: trained animals to look at (open the folder with
  **Browse…**).
- `GUIDE.md`: everything about the program.

An animal is **one file** (`.toml`): its body and how it moves, together.
To hand in your animal, hand in that one file.

Every joint is driven by an oscillator of a central pattern generator (CPG),
like the spinal cord of a real animal; training finds how the oscillators
should swing.

## 1. Design: ✏ Design

Click **✏ Design** at the top. On the left is an animal's file, in the
middle its shape, on the right what the numbers mean.

1. Choose an animal to start from (the list at the top left) and click
   **Save as…**: give it your own name, e.g. `anna-spider.toml`.
2. Change the name at the top of the file: `name = "Anna's Spider"`.
3. Change numbers. The picture follows at once.
4. Click a part in the picture: its lines in the file light up. Or put the
   cursor in the file: its part lights up.
5. **💾 Save** when you like it.

Each `[[segment]]` is one part of the body: a box, and the joint that holds
it to the part it hangs off. Segment 0 is the torso; every other segment
hangs off an earlier one (`parent`), so the parts make a tree.

| | field | what it does |
|---|---|---|
| the part | `length`, `width`, `depth` | the box: size forward, up and across (m) |
| its joint | `parent` | the segment it hangs off |
| | `attach` | where along the parent: −1 back end, 0 middle, 1 front end |
| | `side` | where across the parent: −1 left side, 0 middle, 1 right side |
| | `angle` | pointing up (+) or down (−) at rest (degrees) |
| | `splay` | turned sideways at rest (degrees) |
| | `axis` | what the joint turns around: `"pitch"` up and down, `"yaw"` sideways, `"roll"` a twist |
| its movement | `amplitude`, `offset`, `phase` | how far, around what, and when in the beat the joint swings |
| | `mirror = true` | also build the copy on the other side: a pair of legs |

A body need not be the same on both sides. A segment without `mirror` is
built once, on the side its `side` says: give the left and the right
different segments for a lopsided animal (`tripod.toml`), or mix pairs and
single parts (`fiddler-crab.toml`).

The rules (a number outside them shows in red, and the animal cannot
race): boxes 0.1 to 1 m long and 0.05 to 0.3 m wide; at most 16 boxes,
mirror copies included; at most 0.03 m³ of boxes in all. Every joint has the
same motor.

`fixed = true` at the top fixes segment 0 to the ground: a robot arm's base.

## 2. Train: 🏁 Race

Click **🏁 Race**. Under **Train**, on the left:

1. **Creature**: your animal.
2. **Task**: what it should be good at:
   - `race`: go far;
   - `upright`: go far on its legs only (body or tail on the ground: it has fallen);
   - `stand`: stay standing while being pushed;
   - `jump`: jump high;
   - `turn`: turn around;
   - `draw`: draw circles with its tip (the far end of its last part),
     as a robot arm does.
3. **Change**: what training may change: only its movement, or its body
   sizes too, or even its body plan (adding and removing parts).
4. **Time**: quick (1 minute), normal (5 minutes), long (15 minutes).
5. Click **🎓 Train automatically**.

Training tries thousands of versions of your animal, each from a few
different starts, and keeps the best. Then it saves it next to yours, as
`anna-spider-race.toml` (the task's name at the end), and races it against
the one it came from.

An animal does not do exactly the same every time: in another lane, or next
to other animals, it lands a tiny bit differently, and a walking body
magnifies tiny differences. Training looks for movements that work from
many starts, but now and then a trained animal still stumbles.

To improve it, train the trained one again (it goes on from what it learnt),
or try a longer time. If training finds nothing better, change the body.

## 3. Race

Tick the animals to race on the left and click **▶ Start race**. **Score**:
by distance, or by the circles each one's tip draws. **environment seed**:
hills, a slope and slippery ground.

## 4. Hand in

Hand in your trained file, e.g. `anna-spider-race.toml`: one file, body and
movement together. Copied into any folder, it races as it is.
