# CPG Arena Cup

The class competition: a knockout, one against one, and the winner goes on to the next round. A race (side by side on the same track) or sumo (push the other creature off the platform). Only the winner of each match is announced; the details are saved for the teacher.

## Start

Unzip the folder anywhere and double-click **`arena-cup.exe`** (Windows 10 or 11; no Python needed). If Windows says it protected your PC from an unknown app, click **More info**, then **Run anyway**.

It opens the `creatures` folder next to it, with three example creatures to try the cup with. For the competition, copy the students' `.toml` files into a folder of their own and open it with **Browse…** in the top bar (or start `arena-cup.exe <folder>`). Keep that folder out of the students' reach: the results are saved in it.

## Run the cup

1. Choose **race** or **sumo**, and choose the field: an environment seed (0 to 9999) gives the hills, terrain, slope and friction of the cup. Press **New field** for a random one, or click the number and type a chosen seed (the same seed always gives the same field). The physics are those of training: with this seed in the Train tab of `arena-gui`, students train on exactly this field. Races in the cup last a minute.
2. Tick the competitors on the left, then press **Random draw**: they are drawn at random into a bracket (some get a bye when the number is not a power of two).
3. Click a match in the bracket, or **Play the next match**. The two creature files are read from the folder at that moment. A countdown, the match, a drum roll, and the winner.
4. Once a match has been played, the draw is fixed until the cup has its champion.
5. **Every round can have its own field.** Before the first match of a round, the panel shows that round's field (**Field of the semi-finals**, for example): keep it, press **New field**, or type a seed. Once a match of the round has been played, its field is fixed, so all matches of a round are on the same field. A round keeps the field of the round before unless it is changed. The bracket shows each round's environment.

**Full screen** for the projector: the button in the top bar, or F11; Esc leaves it. Prepare the draw first. Then **Space** (or Enter) plays the next match and, after the winner is announced, goes back to the bracket; **S** skips to the result (the match is still fully simulated). Untick **Sound** to play without sound.

## Results

After every match, everything is saved in `cup-results/` in the competitors' folder: a `.json` file (the draw, the field of every round, every match with what decided it, and the two creature files as they were played) and a `.csv` table for a spreadsheet. Nothing of it is shown during the cup, so the suspense stays.

**Open a saved cup…** opens such a `.json` file again, also after the program was closed: click a played match to watch it again (with the creatures as they were played, so the same winner even if a student changed the file since), or go on with an unfinished cup.
