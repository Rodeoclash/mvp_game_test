# Time-Slice FPS: Prototype Spec

Working title: none yet. This spec covers the browser prototype only. Its single purpose is to find out whether the mechanics can be tuned into something fun before a rebuild in a real game engine.

## 1. Concept

A multiplayer first-person shooter played in simultaneous turns. Every player plans one short slice of game time (1.5 seconds to start), then all plans resolve at once. Nobody aims and clicks at enemies. Instead each player marks a zone to watch, and their character fires automatically at any enemy who enters it.

Goals:

- Positioning and prediction decide fights, not reaction speed. Playable at any age.
- Latency has no effect on outcomes, because all plans are locked before anything resolves.
- Fully deterministic, so any match can be recorded and replayed exactly (Quake demos are the reference). Recording is not built yet (section 9.6).

## 2. Core loop

A match is a sequence of slices. Each slice has two phases.

```mermaid
flowchart LR
  P[Planning phase<br/>up to 20 s wall clock] -->|all Ready, or timer expires| R[Server resolves slice]
  R --> A[Action phase<br/>1.5 s game time, shown at 0.5x]
  A --> P
```

### 2.1 Planning phase

- The world is frozen at the end of the previous slice.
- Each player ghost-walks their next slice: they control a preview of themselves with normal FPS controls, and a time budget drains as they act.
- Each player can place one overwatch zone (section 4) and throw one grenade (section 5.1).
- The phase ends when every player has pressed Ready, or when `PLANNING_SECONDS` runs out, whichever comes first.
- The client sends its draft plan to the server when it has changed, at most every 100 ms. It stops 200 ms before the server's timer expires, so that the last draft arrives in time. If the timer expires before a player presses Ready, the server uses their latest draft as it stands. Unplanned time is spent standing still.
- The player can re-watch the previous action phase at any point during planning, from their own eyes and as it was shown. The planning timer keeps running and stays in view. The plan so far is left as it is, and the first input that would change it ends the replay instead.

What a player sees while planning (enemies out of sight are not hidden yet, see section 13):

- Enemies in line of sight, frozen where the last slice ended, each with an indicator of the direction and speed they were moving at that moment.
- Where the other players went in the slice just played, as far as the player had them in line of sight, so that one can guess where they go next: a thin line in the colour of each from a faint body at the start, with an arrowhead every 10 ticks whose spacing shows the speed. What counts is each tick by itself: from the eye of the player where they were then, whichever way they looked, to any point of the other's body. So somebody who crosses a doorway leaves only the piece in the doorway, and a way that was seen in parts is several pieces, never joined. A piece that ends with a death in sight ends in a cross. There is none for somebody who stayed within `TRAIL_MIN_DISTANCE` of where they began, in the first slice, or during the playback, and none of what happened after the player's own death. What is shown is a rule of the core (`sim_trails`), and bots are told the same. T hides these trails and shows them again, and `TRAIL_MODE` decides whether a match begins with them.
- Bullets and grenades, frozen (section 5).
- Around the ring of their own zone while it is up, an arc for the time that it takes to aim right now, standing still and with the target in the centre of the view, as a share of the longest time possible. The panel of the zone says it in seconds, and for how long the zone has been live. The timeline has a band for each time that a zone is up, with the part marked in which it is settled.
- Nothing about any other player's plan.

### 2.2 Action phase

- The server resolves all plans together on a fixed timestep and sends each player the result.
- Each client plays the result back in first person at `PLAYBACK_SPEED` (0.5x, so a 1.5 s slice takes 3 s to watch).
- When playback finishes, the next planning phase begins.
- A meter around the ring of the player's own zone fills as they aim at a target in it. It is full, and turns white, from the first shot until the target is gone (section 4.3). Nothing shows how far the others have aimed.

### 2.3 Time budget

The budget is the slice itself: `ACTION_SECONDS` of game time.

- Moving advances the clock, and so does turning. Both are done at once if the player walks and turns.
- Turning is limited by a maximum turn rate (`TURN_RATE_DEG_PER_S`, 720 to start), standing, walking, or in the air: half a turn takes a quarter of a second. Whoever stands pays for it with time that could be banked, whoever walks turns along the way.
- Holding the Wait key advances the clock with no movement, for plans such as "hold, then step out".
- Being in the air advances the clock without any input. Only a slice that begins in mid-air stays frozen until the first input.
- A throw takes one tick, in which the player can also walk and turn (section 5.1).
- A zone takes no time of its own, but while one is up the player walks more slowly (section 4.2).
- Any time left at the end is spent standing still.
- Time spent standing still without a zone up is banked for the next slice (section 2.4).

A large, prominent budget bar is always on screen during planning. It is drawn as a timeline of the slice, with segments for movement, turning on the spot, waiting, time in the air, and unspent time, and with a band for the time that a zone is up. The timeline design must leave room for later actions that block firing, such as reloading and weapon switching.

### 2.4 Banked time and burst

Whoever waits gets to move faster afterwards. This rewards an ambush as well as a pause before crossing a doorway.

- Every tick of a slice in which a living player does nothing and has no zone up is banked. Waiting and time left at the end both count. A tick spent turning, throwing, or watching does not: a player rests or watches, not both.
- What a slice banks replaces what was banked before, spent or not. So it is at most one slice's worth, and nothing builds up over several slices. A player who respawns has nothing banked.
- In the next slice, the first `banked` ticks in which the player does anything are burst frames, also those spent turning on the spot. In them, the walking speed and the turn-rate cap are multiplied by `BURST_FACTOR`. Gravity, the speed of a jump, and everything else stay as they are. A burst frame with a zone up is slowed like any other (section 4.2).
- A plan is still at most one slice long. A burst gets a player farther, not longer.
- Moving faster makes aiming take longer, by the usual rule for the shooter's own speed (section 4.3). There is no special case for a burst.

With the start values, a player who did nothing for a whole slice covers 23.6 m in the next one instead of 15.75 m, and can turn 18 instead of 12 degrees per tick.

## 3. Controls

Desktop browser, mouse and keyboard, pointer lock. The first click on the view only captures the mouse. Escape releases it.

| Input | Planning phase | Action phase |
| --- | --- | --- |
| W A S D | Move the ghost; drains budget | None |
| Mouse | Turn the ghost's view, at the turn-rate cap. Drains budget while the ghost stands, and comes free with a tick that is spent on something else. The cap is higher in a burst (section 2.4) | None (view follows the planned path, and the target while firing) |
| Space | Jump | None |
| F (hold) | Wait: advance the clock without moving, which banks time for the next slice. With a zone up this is watching in place, and banks nothing | None |
| Left click | Raise the overwatch zone at this point of the plan, anchored on the world point under the crosshair. One that is already up is lowered there, and the new one starts to settle afresh. Before any time has passed, this moves it. A fourth in one plan is refused. While a throw is armed, make the throw at this point of the plan instead, which takes one tick | None |
| Mouse wheel | Size of the zone that is up, for all the time that it is, or of the next one; also while a throw is armed. A kept zone keeps its size | None |
| Right click | Take back the throw, armed or made. Without one, lower the zone at this point of the plan | None |
| G | Arm the throw of a grenade, whose arc then follows the view (section 5.1). Pressing again takes it back, armed or made | None |
| E | Only while no time of the plan is spent: keep the zone that was up as the previous slice ended, with its anchor, size, and age | None |
| R | Rewind the ghost to the start of the slice and clear the plan | None |
| Enter | Ready (locks the plan; pressing again unlocks while the phase is open) | None |
| V | Re-watch the previous action phase, as it was shown. Pressed again, it restarts. Any other input that plans (moving, jumping, waiting, a click, the wheel, E, G, R, Enter, or a turn of the mouse by more than a nudge) ends it and does nothing else | Restart playback |
| T | Show or hide where the others were seen to go in the previous slice (section 2.1) | The same, for the next planning phase |
| H | Show or hide the keys | Show or hide the keys |
| Tab (hold) | Scoreboard, in rooms only | Scoreboard, in rooms only |
| ` (backquote) | Tuning panel, in the sandbox only | Tuning panel, in the sandbox only |

The rules only need a control for the throw. Which key it is, G to start, is the client's choice.

A throw has no power to set: only how far up or down the player looks decides how far it goes. A throw that is still only armed when the player presses Ready is not made.

## 4. Overwatch zone

### 4.1 Behaviour

The starting variant is world-anchored:

- The player marks a point in the world. A cone runs from the player's eye to a circle around that point.
- A zone is a window of time. It is raised at one point of the plan and lowered at a later one, or stays up to the end of the slice. A plan has room for up to three, one after the other. Without a zone up nobody shoots.
- While it is up, the zone is live whenever the anchor is inside the player's field of view and not blocked by level geometry. It follows the anchor as the player moves and turns.
- An enemy counts as soon as some of its body is inside the cone and some of it shows, like the head over a desk. The player aims at what shows: the middle of the body if that is in sight, or else the chest, or else the head (section 13).
- When an enemy is inside the live cone and in line of sight, the player turns the weapon there at once, but fires only once the zone has been on that same enemy for long enough to aim (section 4.3): at once at best, 0.1 s with a zone that has just been raised, and 0.37 s at worst without a burst. Then it goes on automatically at the weapon's fire rate. Another target, or a tick without one, starts the aim again. So whoever crosses a watched opening fast enough gets through, in a burst above all.
- While there is such an enemy, the player aims at where a shot would lead, also between two shots, and the playback shows that. The view that the plan led to stays as it is: it decides where the player walks, whether the zone is live, and how long the zone takes to aim.
- A zone that is up as the slice ends can be kept by the next plan: it goes on with the same anchor and size, and its age goes on as well. That costs one key press (E), not nothing, so that holding a position is a choice made every slice. If the plan does not keep it, the slice begins without a zone.

Two other variants are to be selected by a constant `ZONE_MODE`, so they can be compared in playtests. They are not built yet, and neither is the constant: every zone is world-anchored.

| `ZONE_MODE` | Behaviour |
| --- | --- |
| `world_anchored` (default) | As above |
| `screen_fixed` (not built yet) | The circle is fixed to the screen and sweeps with the view for the whole slice |
| `after_move` (not built yet) | The zone only becomes live once the player has stopped moving |

### 4.2 The trade-off

Movement is sacrificed for shooting. When to watch is the choice:

- While a zone is up, the player walks at `WATCH_MOVE_FACTOR` of the speed that they would have, in a burst as well. Turning, jumping, and throwing stay as they are.
- Time with a zone up is not banked (section 2.4).
- Time without one is time in which the player cannot shoot. Whoever crosses an opening right then gets through, and trails tell the others when that was (section 2.1).
- A large zone costs no time, but takes longer to aim (section 4.3).

### 4.3 Aim time

There is no luck in shooting. A shot flies exactly at the point that the zone aims at, so a guess that comes true is rewarded. What differs is who gets the first shot. A zone fires at a target once it has aimed at that same one for long enough, and that takes, in ticks:

- `AIM_BASE_TICKS`: in full for a zone that has just been raised. It falls evenly to nothing by the time that the zone has been live for `AIM_SETTLE_TICKS`. Whoever is there first, and has watched for a while, shoots first. Another zone starts from the beginning, also one at the same place.
- `AIM_ZONE_RADIUS_TICKS`: added in full for the largest zone, nothing for the smallest, and in proportion in between. A small zone rewards precise placement.
- `AIM_SELF_SPEED_TICKS`: added in full for a shooter who moves at `MOVE_SPEED`, and in proportion to the speed, so more in a burst.
- `AIM_OFF_CENTRE_TICKS`: added in full for a target at the edge of the view, and nothing for one in the centre. Something in the corner of your eye takes longer to aim at.

These conditions change from tick to tick. What counts is what is needed in the tick at hand: every tick on the same target is one tick of progress, whatever the conditions were, and the zone fires in the first tick in which the progress is at least what that tick needs. So whoever runs up and stops fires as soon as one who stood there all along. After the first shot nothing is left to aim: the following shots come at the fire rate for as long as the target stays, also if the shooter then starts to run. With all four `AIM_` constants that add ticks at 0 a zone fires at once. Section 13 has the exact rule.

The constants describe the one weapon there is; other weapons would bring their own.

## 5. Bullets and damage

- Bullets are entities in the world, not hitscan. They travel at `BULLET_SPEED`, obey the same fixed timestep as everything else, and hit whatever they physically reach.
- A bullet still in flight when a slice ends stays in the world, frozen, and continues in the next slice. Players can see frozen bullets while planning.
- Shots are aimed at the target's position with lead for its current velocity, and go exactly there. One that misses was fired at somebody who changed course while the bullet was on its way, or something of the level or another player was in its way.
- If two players enter each other's zones in the same slice, both fire. Mutual kills are possible. A player killed mid-slice stops firing; bullets already in flight continue.
- One weapon: a submachine gun. Unlimited ammunition, no reloading.
- `PLAYER_HEALTH` 100, `BULLET_DAMAGE` 40: three hits to kill, which take 0.2 s from the first shot to the third.

### 5.1 Grenades

- A plan can hold one throw, beside its zones. It takes one tick, in which the player can walk and turn as in any other. Looking up to aim and back takes time as well.
- The throw is made at any point of the plan. The grenade leaves the eye there and then, from where the player is at that moment, always at `GRENADE_SPEED`. At the horizon and below it goes along the centre of the view. Above the horizon it goes up `GRENADE_PITCH_SCALE` times as steeply as the player looks, at most 89 degrees. So only the pitch decides how far it goes, up to about 31 m on level ground, and for that a look 17 degrees up is enough, which keeps the place where it lands on the screen.
- It is a ball of `GRENADE_BODY_RADIUS` and a rigid body of the physics engine: it flies under `GRAVITY`, collides with the level with `GRENADE_RESTITUTION` and `GRENADE_FRICTION`, spins, and rolls. On a walkable surface it stays where it is once it has all but stopped. Players do not stop it.
- It does not stop where it lands. In the open it bounces and rolls on for a few metres. Walls and furniture stop it.
- It goes off `GRENADE_FUSE_TICKS` after the tick of the throw. That is 2.25 s, one and a half slices, so always in a later slice: half-way through the next one if it was thrown as the slice began, and later by as much as the throw was. Everyone sees it, frozen, during the planning phase in between.
- The blast hurts every living player within `GRENADE_RADIUS` whom the level does not shield, the thrower included: `GRENADE_DAMAGE` at the grenade, falling evenly to nothing at the radius.
- Each player has one grenade. A player can throw again two slices after the slice of the throw: thrown in slice N, the next throw is possible in slice N+3, whether or not the player died in between. A throw without a grenade is ignored, and the rest of the plan is played.
- Nothing about a grenade is random. While planning, the client can show the whole path of a throw up to the blast, for the plan as it is so far.

## 6. Match rules, win and lose

- Free-for-all deathmatch, 2 to 6 players, Quake deathmatch rules.
- A kill scores one frag for the shooter or thrower. A death by one's own grenade costs one frag.
- A death by falling out of the level is to cost one frag as well. This is not built yet: nothing checks for a fall, and all levels are walled in.
- A dead player respawns at the start of the next slice with full health and no banked time, at the spawn point farthest from all living enemies (chosen deterministically). On a level with sides, it is one of its own side that the seed of the match picks (section 7.3).
- The match lasts `MATCH_SECONDS` (600) of wall-clock time and ends at the first slice boundary after that.
- Win: the most frags when the match ends. A tie for first is a shared win. Everyone else loses.
- No anti-turtling rule to start. Whether turtling happens is one of the things the playtest is meant to show.
- A player who disconnects stays in the world, standing still, until they reconnect or the match ends. Their slot in the room is kept.

## 7. Level

- Four greybox levels:
  - `office02`: the head office of a tech company, three open floors in a lot of 110 x 60 m, with three wide lanes, made for two sides that fight over one flag. The first level of a new room. See section 7.3.
  - `office01`: one floor of offices around a hall with cubicles, with doorways, full-height walls, and partitions low enough to throw over.
  - `campus01`: a site of 70 x 60 m with an office building of two floors on it and open ground around. It has room for close, middle, and long range, and for shooting up and down. See section 7.2.
  - `arena01`: two floors, ramps, cover, and jumping. Quake's DM1 is the reference for layout and flow. The sandbox plays here, and so do most golden demos.
- `office02`, `office01`, and `campus01` are for rooms. On all of them, no spawn point is in sight of another. On `office01` and `campus01`, nobody can stand where they see the spawn point that is farthest from them. Otherwise a lone enemy, who always respawns there, could be shot in every slice. On `office02`, nobody outside a car park sees a spawn point in it.
- Each is defined in a data file, with a global `ARENA_SCALE` so the overall size can be tuned without editing the level. The right size is unknown.
- Players are to use one simple rigged model with idle, run, jump, fire, and death animations, tinted per player. Bare capsules make the action phase too hard to read. The model is not built yet: a player is a tinted capsule with a visor, a name, and a health bar.

### 7.1 Bots

Bots take the place of players. The simulation core computes a bot's plan from the world state at the start of the slice, the trails of the slice before, its style, and its memory, and the plan is then treated like anyone's. The same of all of these always give the same plan.

A bot gets what a player gets, and nothing more:

- **Its view.** It sees what is within 45 degrees of the middle of its view and in line of sight from its eye, in the state that its slice starts from: players, and the grenades and bullets of others. Of a player in view it knows the place, the view, and the health, but not the banked time, nor how far that one has aimed or reloaded, nor whether that one has a zone up.
- **The trails** of section 2.1: the pieces of the way on which it had somebody who moved in line of sight, also behind its back, where on them that one had a zone up, and whether that one died there. Whoever leaves none stood still or was not in sight, and the bot does not know which.
- **The frags of everyone,** its own state, and where its own grenade is.

What happens in the middle of a slice it does not see. For the rest it has a memory, in every style:

- where it last knew each enemy to be, by its view or by a trail, which way that one looked or went, how much health it had when it was seen, and how many slices ago that was. It forgets that after 8 slices, once it has been there, when it has probably just killed that enemy, and when a trail ends in a death.
- its own health, so that it notices when it is hurt,
- the place that it is walking to with nobody to go for, and the spawn points that it has been to.

What a bot does with an enemy in sight, unless the table says otherwise:

| Style | Behaviour |
| --- | --- |
| Camper | Never walks. Has a large zone up all the time: on an enemy in sight, or else on the farthest visible place on the way to where one is headed. It keeps the zone for as long as it wants about the same one |
| Rusher | Runs at the enemy without a zone, and raises the smallest one within 10 m, or for the last third of the slice. From 5 m on it sidesteps |
| Strafer | Walks sideways, half a second each way, while it faces the enemy, and has a small zone up for the last 0.3 s of each side |
| Peeker | Shoots, moves, and shoots again, for a third of the slice each: it stands with a medium zone, sidesteps without one, and stands with one again |
| Sieger | A peeker that also throws its grenade as the slice begins, at an enemy in view who does not look its way, or at one out of view whom it had in view or in sight no longer than a slice ago and who was not on the move then, when the blast is going to hurt enough |
| Adaptive | In every slice picks one of eight tactics, by playing each of them through against what its enemy is likely to do, and by what has worked against whom in this match |
| Human | Plays like a person: guesses where the others are, follows a goal over several slices, learns habits, and errs. It uses the adaptive bot's tactics |

With no enemy in sight, a bot does the first of these that applies:

1. If it has just been hurt, or an enemy next to it has just got out of its view, and it neither saw anyone a slice ago nor knows from a trail of somebody who could see it, it looks around. It turns right round, and watches as large a zone there as it can. If it is hurt again, it looks to one side, and then to the other.
2. It goes for the enemy whose place it learned last, the nearest of several. It goes to where that one would be after half a slice if it had gone on since on the way that its trail ends, or else to where it was last.
3. It patrols: it walks to one spawn point after another, in an order that follows from the slice number and its player index, and to all of them before it repeats one. They are on every floor and all over a level. On a level with marks (section 7.3) it walks between the objective room and the extraction area of its own side instead.

On the way it looks where it walks, and has no zone up. When it goes for somebody, it stops and raises one in the tick in which it would see the place where that one is or is headed, or else for the last quarter of the slice, on the farthest place on the rest of the way that it sees from there. A rusher walks on with its zone up instead of stopping. On patrol it raises one only once it has arrived. The camper only turns, to a new direction every four slices.

Every bot, the camper included, runs from a grenade that it knows of and that would reach it, towards shelter or as far away as there is time for. Once it has gone off, the bot does as usual for the rest of the slice.

Bots find their way on a grid with a layer for every floor and ramp, linked where a player can walk from one to the next. They do not jump, and they do not walk off ledges on the way to an enemy out of sight. Only the human one does both, where that is shorter: it steps or jumps off a gallery, and jumps over what is low enough. A rusher that sees an enemy on another height goes there by the ramps instead of straight ahead.

Bots turn within the turn rate like anyone, and pay for it with their time. The five plain styles do not plan for a burst. They spend what they happen to have banked, as anyone does whose next frames are not idle. As they watch whenever they stand, that is not much.

The adaptive bot has these tactics once it knows of an enemy, of which the situation leaves some. The enemy is where the bot sees it, or where its trail ends, or where it was last. Against one who went out of sight on the move, holding, pushing, and gathering look and go to where it is headed:

| Tactic | What it does | When |
| --- | --- | --- |
| Hold | Stands and watches the enemy, with a large zone or with the smallest, which aims soonest, or the farthest visible place on the way that it has to come | Always |
| Peek | Goes on until it sees the enemy, stops, and raises its zone. In sight of the enemy, it does as a peeker does | Always |
| Push | Runs at the enemy, in a burst if it has time banked | Always |
| Dodge | Sidesteps, and shoots at the end of each step | Enemy in sight |
| Flank | Takes a way that avoids the place where the enemy would first see it, if that is at most three times as long | Enemy out of sight |
| Fall back | Goes to the nearest place that the enemy does not see, and keeps facing it | The enemy sees it |
| Climb | Goes to where it sees the enemy and the enemy does not see it, or to where it stands higher | There is such a place within reach |
| Gather | Stands without a zone, to bank time for a burst | Enemy out of sight |

Besides, whichever tactic it picks, it throws its grenade as the slice begins under the same conditions as a sieger. At an enemy who faces it, it does not, as looking up takes its zone off the enemy and starts the aim again.

It plays every tactic through for a slice, by the rules of the game, against up to four things that the enemy may do: stand, come closer, dodge, or get away. How much each of these counts follows from what that enemy has done so far, and twice as much for what it has just done: whoever went towards the bot probably goes on, and whoever is in view and left no trail probably stays. How long every zone takes to aim is part of the rules that it plays by. Everyone else in its view who sees the bot is taken to stand and shoot at it. Of whoever is out of its view it knows nothing, so it plays as if the enemy were where it knew it last, and nobody else around. The outcome counts health and frags won and lost, who has whom in view in the end, how much closer it got, and the time that is banked. That is how it finds out when to have a zone up. It minds its own losses more while it leads, and less while it is behind. The longer nothing happens, the more it wants to get closer.

It does not foresee the plan of anyone. It does assume that an enemy moves and shoots as it would itself in that place, and knows where the bot is.

It also remembers, for each player:

- how much that player tends to stand, to come closer, to dodge, and to get away. A trail tells that if it covers at least 10 ticks, by how far its player got in that time. Without a trail it counts what the bot saw at both ends of the slice, and nothing if it did not. The latest slice counts a quarter.
- what each tactic has brought against that player, apart for enemies in sight and out of sight: 100 for a frag, half of the health that it saw the enemy lose, less the health that it lost itself, and 50 less again for a death. Part of that is added to what the forecast says, against this player and against anyone.
- which tactic has just failed against that player, as it lost more than it won. It does not pick that one in the next slice.

A small whim, which follows from the slice number, keeps it from being predictable when two tactics are about as good.

The human bot gets to know no more than the others, and adds five things to the adaptive one:

- **Where everyone may be.** For each enemy out of view it keeps a probability for every patch of about 2 x 2 m of the floors. A trail puts all of it where the trail ends. From there, and without a trail from where the bot took the enemy to be, it spreads as far as that one can have got since, at the pace that it usually goes. It is cleared where the bot sees the floor and nobody is there. A bullet in view that nobody whose place it knows can have fired, a grenade just thrown, and being hurt by somebody unseen shift the belief to where that can have come from. An enemy who has died, by its trail or by what everyone has scored, is at the spawn points far from everybody whose place the bot knows, or on a level with sides at any of its own side. From there it thinks on to the middle of the coming slice: an enemy on the move most likely goes on along the way that its trail ends and along the ways that it often takes, as fast as it usually goes, and one who often stands most likely stays. The bot watches where somebody is likeliest to come into view then, and throws grenades at where somebody very likely still is.
- **Goals for several slices.** It hunts an enemy where that one most likely is, flanks by a way around, holds a place that overlooks the way the enemy would come, recovers out of sight after it was hurt or killed, or denies a place with a grenade. To pick one, it plays each through for three slices against enemies where they may be. It keeps the goal until it gets there, until that has taken too long, or until it no longer believes that the enemy is there. A hunt follows the trail of its enemy. An enemy in sight comes first. The tactics of the single slice are those of the adaptive bot, and walking on or watching for the goal.
- **Habits of each enemy.** Beside those that the adaptive bot counts, and like those from trails and from what it sees: the ways it takes, how fast it goes, how long it holds a place, whether it comes back to where it has been, and whether it throws grenades at somebody who stands. From trails it also learns the rhythm of an enemy: in which sixths of a slice that one tends to have a zone up. If there is one in which it rarely has, while it usually has in another, the bot reckons with that and weighs a dash that begins just then.
- **When to stop and watch.** On the way to its goal it works out when enough of the places where somebody may be come into sight. It weighs stopping `AIM_SETTLE_TICKS` before that, so that its zone has settled when somebody shows, against stopping half-way, running on without a zone, and not going at all.
- **Human limits.** When something new comes into view, it loses a part of the slice. It puts its zones a little off and too large, but knows how far off that usually is, and does not pick one so small that it would miss the enemy, forgets a part of what it believes in every slice, weighs only some of its options, misjudges them a little, and takes more risks after a death. There are three levels of skill, novice, average, and expert. Bots in rooms are average; the others are for `just selfplay`.

It picks the size of a zone by how sure it is: every tick that a larger one takes longer to aim counts against what more it covers. It also reckons with being known: whom it had in sight while it moved knows where it is.

This is what it knows when it plans, next to what a person at the client has:

| What | A person | The human bot |
| --- | --- | --- |
| The view as the slice starts | A screen 90 degrees wide | The same within 45 degrees of the middle, up and down as well |
| An enemy in view | Place, view, health, and an arrow for speed and direction | Place, view, and health. Speed and direction come from the trail |
| Banked time, aim, reloading, and zones of others | Not shown | Not told |
| Where the others went | The trails, as far as they were in line of sight, with a cross for a death | The same trails |
| When the others had a zone up | On their trails, tick by tick | The same, of which it remembers a tendency for each sixth of a slice |
| Whoever leaves no trail out of view | Nothing. They stood still or were not in sight | The same, so it takes them to be anywhere that they can have got to |
| Itself | Health, banked time, the zone that it can keep and its age, its grenade or the wait for the next one | The same |
| Frags | Those of everyone | The same |
| Bullets in view | Place and direction, not whose they are | The same |
| Grenades in view | Place, time left, and whose they are | The same |
| What was before | What they remember | Its memory: last places and health, habits, ways, pace, rhythm, and its goal, of which it forgets a part |
| The level and the rules | What they have learned | All of both, and it plays a few options through |

Where the two are not even:

- A person watches the whole slice from their own eyes, and again as often as they like. So they see who crossed their view in the middle of it, and shots and hits. The bot only sees how it ends.
- A person reads who hit and killed whom in the list of hits. The bot has to conclude who died from the frags and the trails.
- As long as traces and states are not filtered (section 9.3), the client also shows a person what this bot is not told, on purpose: the health of everyone in the list of players, all grenades through walls, and enemies out of sight whom the ghost walk gets to see.
- The bot reads places and paths to the millimetre, where a person guesses them from the screen.

The memory is a block of bytes that the core hands out with each plan and gets back with the next state. The server keeps it and never looks inside. A memory that is damaged, or from another version, counts as empty.

### 7.2 The campus

The level is 70 x 60 m, inside a wall of 8 m, and looks the same when it is turned by half a turn.

- **The building** stands in the middle, 40 x 24 m, with two floors 3.5 m apart and no roof. It has four entrances: a wide one in the middle of each long side, and a door in each short side.
- **The lobby** runs through the building from one main entrance to the other. It is 16 m wide and open to the top in the middle. A gallery runs around it upstairs, with a parapet of 0.6 m that hides the legs of whoever stands behind it, and all of those who stay back from it.
- **The wings**, one on each side of the lobby, have rooms and a corridor downstairs and three rooms upstairs, with doors in other places on each floor.
- **Four ramps lead up**: two in the lobby, at opposite corners and in full view, and one in the corner room of each wing, out of sight.
- **Balconies** over the two main entrances, and windows in most outer walls, on both floors. The sills of the upper floor are 0.6 m high, so that those outside can shoot at whoever stands at the window.
- **Outside** there are 18 m of forecourt on the long sides and 15 m on the short ones, with parked cars, planters, low walls, and containers. The low ones, up to 1.4 m, hide a body but not the eyes of who stands behind them. The containers hide everything. The longest free lines are over 50 m.
- **Between the floors** there are lines from the gallery to the lobby, from the balconies to the forecourt, and from the upper windows to the ground around the building.
- Four players spawn outside, in walled corners, two in rooms downstairs, and two upstairs.

### 7.3 The headquarters

`office02` is for two teams and one flag that has to be carried back to one's own end of the lot. Neither exists yet: until then it is played as a deathmatch like the others. What is there is the level, spawning by side, and the marks for the rest. The one half is the mirror image of the other. `sim/examples/mapgen/office02.rs` holds the level as code, and `just mapgen` writes the file.

It is open, in the manner of Dust: fights at 15 to 40 m are to be the normal case, so there are no small rooms, no corridors, and little but large cover.

- **The lot** is 110 x 60 m inside a fence of 5 m. At each end is a car park with the four spawn points of a side, each in a bay behind a van, and its extraction area in the middle. A wall of 3 m closes it off, with a gate of 8 or 9 m to each lane.
- **Three lanes** lead from one car park to the other: one in front of the building, one behind it, each 16 m wide, and one through the hall. They meet on the forecourts, 12 m deep, and in the middle, where the hall has an entrance of 8 m to each side.
- **The bends.** In each lane outside, a block at the building and one at the fence leave 8 m each, on opposite sides, and in the hall a core of 5 x 9 m stands in the middle. So no line goes from one car park to the other, and one crosses a lane in bounds.
- **The building** is 44 x 28 m, with three floors 4 m apart. The ground floor is one hall with eight pillars and an entrance of 8 m on every side. The first floor is open decks around the atrium, with windows all around, and the second is an open roof deck.
- **The objective room** is on the roof deck, in the middle, about 14 x 9 m, with openings of 5.5 m to each side and one of 7 m towards the atrium. It is about 90 to 105 m on foot from a spawn point, nine to ten slices at `MOVE_SPEED`.
- **Stairs** are 4 m wide and open to the side. From the hall, each side has one along the back, one along the front, and one in the atrium. From the first floor, each has two on its deck, and one leads over the atrium. Any one flight for each floor is to be enough to get to the objective room.
- **Windows are openings.** The sills and parapets of the upper floors are 1.25 m high: a player's head shows over them, and nobody jumps over one from the floor. The rails inside are 1 m high, and one can jump over them.
- **Cover** is either 1.2 m high, so that a head shows over it, or at least 2.2 m, so that nothing does.
- **Long lines** run about 60 to 70 m outside, along the car parks and forecourts and from a car park into a lane, and about 43 m on the decks from end to end.
- **Marks.** A level can give each spawn point a side, 0 or 1, and have named zones: here `objective`, `extract_0`, and `extract_1`, after the sides. The client shows the zones. No rule reads them yet.
- **Spawning by side.** The players are dealt to the sides in turn, by slot: 0 to the west, 1 to the east, 2 to the west, and so on. They begin and respawn on their own side.

## 8. Tunable constants

Every value below lives in one config file, `server/config/config.exs`, under its name in lower case. Changing a value must not require touching code.

The first table is passed into the simulation at match start. The second belongs to the rooms and the client, and the simulation never sees it. Demos store the first.

| Constant | Start value | Meaning |
| --- | --- | --- |
| `ACTION_SECONDS` | 1.5 | Game time per slice |
| `TICK_RATE` | 60 | Simulation steps per second of game time |
| `TURN_RATE_DEG_PER_S` | 720 | Maximum view turn rate, whatever else the player does |
| `MOVE_SPEED` | 10.5 m/s | Run speed |
| `BURST_FACTOR` | 1.5 | What run speed and turn rate are multiplied by while a player spends banked time (section 2.4). At least 1, which turns bursts off |
| `JUMP_VELOCITY`, `GRAVITY` | 6 m/s, 20 m/s² | Jump arc |
| `ARENA_SCALE` | 1.0 | Multiplier on level dimensions |
| `PLAYER_RADIUS`, `PLAYER_HEIGHT` | 0.4 m, 1.8 m | Size of a player |
| `STEP_HEIGHT` | 0.3 m | Highest step that a player walks up without jumping |
| `MAX_SLOPE_DEG` | 45 | Steepest surface that a player can walk on, and a grenade can rest on |
| `ZONE_MODE` | `world_anchored` | Zone variant (section 4.1). Not built yet, so not in the config |
| `ZONE_MIN_RADIUS`, `ZONE_MAX_RADIUS` | 0.5 m, 4 m | Zone size range at the anchor |
| `WATCH_MOVE_FACTOR` | 0.5 | What walking speed is multiplied by while a zone is up (section 4.2). At most 1, which slows nobody |
| `AIM_BASE_TICKS` | 6 | Ticks in a row that a zone that has just been raised is on the same target before it fires at it, at the least (section 4.3) |
| `AIM_SETTLE_TICKS` | 20 | Ticks for which a zone has to be live until nothing is left of `AIM_BASE_TICKS`. With 0 it never gets less |
| `AIM_ZONE_RADIUS_TICKS` | 6 | Ticks added for the largest zone |
| `AIM_SELF_SPEED_TICKS` | 6 | Ticks added for a shooter running at `MOVE_SPEED` |
| `AIM_OFF_CENTRE_TICKS` | 4 | Ticks added for a target at the edge of the view |
| `FIRE_INTERVAL_TICKS` | 6 | Ticks between shots (10 shots per second) |
| `BULLET_SPEED` | 400 m/s | Bullet travel speed |
| `BULLET_DAMAGE` | 40 | Damage per hit |
| `PLAYER_HEALTH` | 100 | Starting health |
| `GRENADE_SPEED` | 25 m/s | Speed at which every grenade leaves the hand |
| `GRENADE_PITCH_SCALE` | 2 | How many times as steep as the view a throw above the horizon is. At least 1, which throws along the view |
| `GRENADE_BODY_RADIUS` | 0.05 m | Radius of the ball that a grenade is, from 0.01 m to the player's radius |
| `GRENADE_RESTITUTION` | 0.2 | Share of its speed into a surface with which a grenade bounces off it |
| `GRENADE_FRICTION` | 2 | Coefficient of friction between a grenade and the level |
| `GRENADE_ROLL_DAMPING` | 20 | Rate per second at which a grenade loses its spin, which slows it down when it rolls |
| `GRENADE_RADIUS` | 6 m | Distance from the grenade at which its blast ends |
| `GRENADE_DAMAGE` | 100 | Damage at the grenade itself |
| `GRENADE_FUSE_TICKS` | 135 | Ticks from the throw to the blast |
| `GRENADE_COOLDOWN_SLICES` | 2 | Whole slices after the slice of the throw in which its owner has no grenade |
| `TRAIL_MIN_DISTANCE` | 0.5 m | How far a player has to get from where a slice began for those who had it in sight to be shown where it went (section 2.1) |
| `EYE_HEIGHT` | 1.6 m | From the feet to the eye, which sees, shoots, and carries the camera |
| `FOV_DEG` | 90 | Horizontal field of view, which also decides whether a zone is live |

| Constant | Start value | Meaning |
| --- | --- | --- |
| `PLANNING_SECONDS` | 20 | Upper bound on the planning phase |
| `MATCH_SECONDS` | 600 | Wall-clock match length |
| `PLAYBACK_SPEED` | 0.5 | Speed of action-phase playback |
| `MIN_PLAYERS`, `MAX_PLAYERS` | 2, 6 | Players that a match needs, and room capacity, bots included |
| `EMPTY_ROOM_TTL_SECONDS` | 300 | How long a room stays open with no human connected |
| `MAPS`, `MAP` | `office02`, `office01`, and `campus01`; `office02` | Levels that a room can choose from, and the one that it starts with (section 7) |
| `MOUSE_SENSITIVITY_CDEG_PER_PX` | 10 | Hundredths of a degree turned per pixel of mouse movement |
| `ZONE_RESIZE_STEP_M` | 0.5 m | What one step of the mouse wheel adds to the radius of a zone |
| `AIM_EASE_SECONDS` | 0.12 | Wall-clock time in which the camera turns onto what the player aims at during playback |
| `TRAIL_MODE` | `all` | Whether a match begins with the trails of all other players on show (`all`) or hidden (`off`) |

## 9. Technical shape

### 9.1 Simulation core

- Written in Rust, compiled to a single WASM module.
- The same binary runs in two places: in Elixir through Wasmex, where it is the authority, and in the browser, where it drives the ghost-walk preview and is to drive demo playback. One binary means the preview and the server result cannot drift apart.
- Fixed timestep, no wall-clock input, no host randomness. Trigonometry comes from `libm`, compiled into the module, not from the host.
- Collision, character movement, ray casts and the motion of grenades use Rapier (with its `enhanced-determinism` feature), owned by the Rust core. The slice loop, the budget, and the rules are our code. So is the shape cast of the player's capsule, because Rapier's own is not precise enough next to large floors.
- Input: the config, the map, and the seed once per match, then for each slice the world state and each player's plan, and for bots their memory and the trace of the slice before. A plan is a list of input frames (move direction, view delta, jump, throw) plus up to three windows in which a zone is up. Every frame takes a tick, and one of zeros is waiting.
- Output: the new world state, a per-tick trace for playback, and a state hash.

### 9.2 Server

- Elixir and Phoenix, following the conventions used in `~/Sites/code/super_api`: tasks in a justfile, Biome for JavaScript, domain logic in contexts reached only through their top-level module, no compile-time xref cycles, no renamed aliases. Tool versions are pinned in Docker images, and mise pins only `just`.
- One process per room under a dynamic supervisor, registered by room id. It owns the phase timers, the plans, and the world state. The seed goes into the world state at match start, and the room keeps it for the demo.
- Clients connect over Phoenix Channels.
- No database. Rooms live in memory. Demos are files on disk.

### 9.3 Anti-cheat

- The server is the only authority. The only thing clients submit that affects the game is a plan. The server validates each plan against the budget and turn-rate rules before resolving.
- No client receives another player's plan.
- Each client is to receive a trace filtered to what its player could see: enemy positions are included only for the ticks where that enemy was in line of sight. This rules out wallhacks. It is not built yet: every client receives everything.

### 9.4 Client

- Three.js for rendering.
- Planning runs the WASM module locally for the ghost walk. The action phase plays back the trace sent by the server.

### 9.5 Rooms

- A room is created at `/r/<uuid>` and shared by link. No accounts; a player enters a display name.
- Any player in the lobby can choose the level of the next match. The room keeps it after the match.
- `robots.txt` disallows everything, and every response is to carry a noindex header. Pages and API responses do; `/health/live` and static files do not yet.

### 9.6 Demos

Recording and the list are built, the viewer is not. Apart from these, there are the golden demos, which test the simulation (`server/priv/sim_fixtures/golden.json`).

- A demo is the config, map id, seed, and every player's plan for every slice, plus the server's state hash per slice. It names the kind of each player and the style of each bot, but no names.
- Every match is recorded and saved when it ends, or when its room closes because everyone has left. A match without a resolved slice leaves no demo, and neither does one that a restart of the server cuts short.
- A player who has left has empty plans in the demo, as in the match.
- A demo page, `/demos`, lists all finished matches, with a link to download each as JSON. It sits behind a shared secret set in the server environment, since it exposes every room's games.
- The viewer is to re-simulate the match in the browser with the WASM module and check each slice against the stored hash. It is to offer slice-by-slice scrubbing, variable speed, a free camera, and following any player's first-person view.

## 10. Out of scope

- Accounts, login, persistence of player identity, statistics.
- Matchmaking and a public room list.
- More than one gun, weapon switching, pickups, armour.
- Ammunition and reloading.
- Sound and music.
- Art beyond greybox geometry and one basic animated player model.
- Teams and any mode other than free-for-all deathmatch.
- Bots that learn beyond a match, plan together, or have a difficulty that players can choose.
- Touch, mobile, and gamepad controls.
- Spectating a live match.
- Any map editor.
- The real-engine version.

## 11. Smallest version that tests whether it is fun

The test: up to six people join a room by link and play a full 10-minute match. Afterwards the designer reads their feedback, watches the demo, and plays it himself. There is no numeric pass mark; the judgement is the designer's. The build has to make that judgement possible, which means it needs the full loop, readable playback, tunable constants, and demo review. It does not need anything in section 10.

Build order, riskiest first. Each step is usable for testing before the next begins. The status is in brackets.

1. **Single-player sandbox.** [Done] Rust core and WASM build, the greybox arena, ghost walk with the budget timeline, zone placement, and local resolve against stationary and scripted moving dummies. This answers the first question (is planning a slice in first person pleasant?) with no networking at all. If this step does not feel good, stop and rework it before building anything else.
2. **Networked loop.** [Done, except filtered traces] Phoenix rooms, channels, phase timers, server-side resolve through Wasmex, plan validation, filtered traces, action-phase playback, re-watch.
3. **Deathmatch rules.** [Done, except the frag for falling out of the level] Health, bullets, frags, respawn, scoreboard, match timer, end screen.
4. **Demos.** [Done, except the viewer] Recording, the protected list page, the viewer.
5. **Readability pass.** [Partly done: velocity arrows, tracers, and hit and kill markers, but no model and no animations] Player model and animations, velocity indicators, bullet tracers, hit and death feedback.
6. **Zone variants.** [Not started] `screen_fixed` and `after_move`, selectable per room.

Four more things are built that are no step of their own:

- **Grenades** (section 5.1) belong to step 3, as an answer to camping.
- **Bots** (section 7.1) belong to steps 2 and 3. They let one person play a match, and show how rules and constants work out before people play.
- **The office and the campus** (section 7) belong to step 3. Their cover keeps a standing shooter from dominating as on the arena, at least between bots (section 12).
- **Banked time and bursts** (section 2.4) belong to step 1, as an answer to standing still that does not forbid it.

A playtest needs steps 1 to 5. Step 6 follows the first playtest.

## 12. Risks and open questions

Numbers here come from matches between bots. They compare rules and levels, and do not say how people play. How far each style of bot is from people is to be measured with `just demostats` once matches with people are recorded.

- **Very little game time per match.** With 20 s of planning and 3 s of playback, a 10-minute match is 26 slices if everyone uses all the time, and 86 if they are ready after 4 s. That is 39 to 129 seconds of game time. Between bots, two make about 5 kills in 80 slices of 1 s in the office, 13 on the arena, and 2 on the campus. Six make about 42, 70, and 19. So a duel of 26 slices of 1.5 s may end with 2 or 3 frags in the office, and with one on the campus. The levers are `PLANNING_SECONDS`, `ACTION_SECONDS`, `MATCH_SECONDS`, `BULLET_DAMAGE`, `ARENA_SCALE`, and the level. Check this in the first playtest.
- **Turtling.** A zone can be kept with one key, whoever stands still aims soonest, and also leaves no trail. Windows add to that: a kept zone has settled, and whoever comes has to walk without a zone, or slowly. In short matches between two bots with slices of 1.5 s (20 matches of 30 slices for each pair), the camper beats the adaptive bot on the arena (194:146), which it lost to by 109:228 with the rules before, and in the office (69:18, before 41:27). The human bot beats it on the arena (187:150), but not in the office (6:51, before 9:44). What speaks against camping is that it banks nothing, and that a small zone covers one way only. The numbers that follow are from before aim times and trails, when shots scattered, and have not been measured again. The wait before a zone fires, the spread of large zones, the slower fire, and slices of 1 s have taken most of the advantage of that between bots (10 matches of 80 slices for each pair). Camper against rusher is 32:35 frags in the office, 116:101 on the arena, and 12:16 on the campus, where it was 145:14, 245:91, and 20:0 with slices of 2 s and none of the rest. The camper still wins its duels in the office (188:155 against all others), but in matches of more players it does worse there than a peeker. On the arena (347:868) and on the campus (44:63) it loses them. The adaptive bot beats it on the arena (312:49) and on the campus (11:7), but not in the office (26:37). If camping dominates between people, the levers are `WATCH_MOVE_FACTOR`, `AIM_SETTLE_TICKS` and the other `AIM_` constants, `TRAIL_MIN_DISTANCE`, a slice limit on keeping a zone, or an objective.
- **Fights without a decision.** Three hits kill 12 ticks after a settled zone first sees its target at best, 18 after one that has just been raised, a fifth of a slice, and 34 ticks at worst without a burst: the owner wants a guess that comes true to end in a kill. The numbers that follow are from a flat wait of 8 ticks and `FIRE_INTERVAL_TICKS` 12, when it was 32 ticks, and have not been measured again. Of the bots that are killed, 21% in the office, 27% on the arena, and 17% on the campus were unhurt when the slice began, after 62 to 64% with slices of 2 s, no wait, and twice the fire rate. So most fights have a planning phase in the middle. With a wait of 15 ticks instead of 8 and zones that did not see heads over cover, it was 21%, 34%, and 23%. With `FIRE_INTERVAL_TICKS` 6 on top of that, instead of 12, it was 42%, 46%, and 41%. A bot begins 85% of its slices with nobody in view in the office, 89% on the campus, and 44% on the arena.
- **Grenade timing.** The fuse ends half-way through the slice after the throw at the earliest, which leaves someone who sees the grenade 8 m to run. Between bots, a grenade hurts an enemy in about one of four throws in the office and one of five on the arena and the campus, and few kill (82 of 875, 101 of 1583, and 28 of 436 throws). That was with slices of 1 s, when it was 5 m. The levers are `GRENADE_FUSE_TICKS` and `GRENADE_RADIUS`.
- **Shots over cover.** A shot at a head over a desk or a low wall now goes where it is aimed, so cover that shows the head protects less than it did when shots scattered. In self-play before that, 17% of the shots go for a chest or a head in the office, 24% on the campus, and 1% on the arena. A zone still does not fire if its anchor is on the cover itself and the target is more than the radius behind that, or if the cover hides the anchor on the way.
- **No short lobs.** Every throw leaves at 25 m/s, and one that is steep enough to come down close by takes longer than its fuse: from a view of about 17 degrees up, it goes off in the air on level ground. So a grenade does not get over a partition to someone right behind it, except off a wall. If that is missed, a lower `GRENADE_SPEED` is the lever, at the cost of range.
- **What bots cannot show.** They notice nothing in the middle of a slice, so they say little about surprise. The human bot guesses where someone went and may jump down from a gallery, but rarely does: five times on the arena and once on the campus in a match of 80 slices with six of them, and never in the office, where nothing leads down. It hears nothing, does not bluff, and aims no throw at a wall to get it around a corner. With average skill it wins its duels on the arena (557:325 frags against all others, 10 matches of 80 slices for each pair) and on the campus (70:59), and is even in the office (159:154), where it loses to the camper (18:45). In office matches of more players it scores less than a peeker (5.6 to 7.5 frags per match).
- **No hidden information.** Every client receives the full state and trace until traces are filtered. A modified client sees everyone, so playtests need players who trust each other.
- **Zone mode.** Which of the three variants is fun is unknown. World-anchored is the starting guess, and the only one built.
- **Planning load.** Twenty seconds to ghost-walk one and a half, raise and lower zones along the way, and press Ready may be too tight for new players or too slow for experienced ones.
- **Reading the action phase.** One and a half seconds of action seen once at half speed may not be enough to understand what happened, even with re-watch.
- **Level size.** Unknown; tied to move speed and slice length. At 10.5 m/s a slice crosses a quarter of the office, and a burst more than a third. The campus is nearly three times as large, and for two players probably too large.
- **Banked time.** Whether people notice what they have banked and use it on purpose is unknown. If it is too strong or too weak, `BURST_FACTOR` is the lever.
- **Six players.** A single slow player sets the pace for the room up to the timer.

## 13. Decisions made while writing this spec

These were not asked in the interview. Each is a starting position and can be changed.

- A Wait key exists, so a player can delay movement inside a slice.
- A slower walk while a zone is up is the concrete form of "sacrifice movement for shooting". It holds whether or not the zone is live, and in the air as well.
- A zone expires with its slice, but the next plan can keep it with one key.
- A zone's age counts the ticks in which it has been live. It stands still while the anchor is out of view or hidden, so nobody settles behind a corner on a place that they do not see.
- A new zone also starts the aim at a target again that the one before was on, even if it takes over without a pause.
- A window of a plan covers the ticks from its start up to, but not including, its end. Two may meet, but not overlap. A window may go on after the last frame.
- There is no hit-or-miss roll. The generator that is seeded per match is in the state. Only spawning on a level with sides draws from it.
- Pitch and yaw share one turn-rate cap.
- Every frame of a plan takes a tick, also one that only turns or throws. Nothing is free, so there is no way around the turn rate.
- In the air without any input, a tick is idle: it is banked, and not a burst frame.
- Respawn is at the start of the next slice, at the spawn point farthest from enemies.
- On a level with sides, the slot of a player decides its side: even slots are side 0, odd ones side 1. At the start and at every respawn the generator of the match picks among the spawn points of that side that have no living player within 5 m. If there is none, it is the one farthest from the living. Players are placed in slot order, and each counts for the next.
- A tie for first place is a shared win.
- Disconnected players stay in the world standing still; they are not removed.
- Demos are files on disk and there is no database.
- The demo list is protected by a shared secret.
- Simulation runs at 60 ticks per second of game time.
- A match starts when every player in the lobby is Ready, with at least 2, of whom one is a connected human. Bots are always Ready. Nobody can join a match in progress.
- When a match ends, its room is back in the lobby under the same link, with everyone who is still connected.
- The slice during which `MATCH_SECONDS` run out is still resolved and played back. The result comes after that.
- A room closes 5 minutes after its last player has left, even in the middle of a match.
- Planning ends early when all connected players are Ready. The planning timer starts after the playback.
- A player whose tab is hidden is still in the match: their draft counts when the timer expires, and the others wait for them no longer than that. When they come back, they are in the current slice.
- One browser is one player per room. A second tab takes over from the first.
- There is no hidden information yet. Every client receives the whole world and the full trace, so sections 2.1 and 9.3 are the target there. Nobody receives another player's plan. The trails of section 2.1 show no more than what was in line of sight, but the client makes them from the full trace. A trace that is filtered to the ticks in which the viewer had each player in sight still holds all of them, but for whether somebody moved far enough in the whole slice, so the server then has to send the trails or say so.
- Also not built yet, and the target where this spec describes them: the zone variants and `ZONE_MODE` (4.1), the frag lost by falling out of the level (6), the player model (7), the noindex header on every response (9.5), and the demo viewer (9.6).
- Players block each other and never push. Within a tick everyone moves against the others as they stood before it. If two living players then overlap, both give way: they lose their walk for that tick, then their jump if that is not enough, and at last stay where they were, without their vertical speed. So players who walk into each other stop less than a step apart, in mid-air they fall, and the result does not depend on player order.
- The dead block nobody. Players can stand on each other.
- The ghost walk is blocked by the other players where they stood when the slice began, so the action can go differently.
- Full air control, no inertia.
- View deltas are integers in hundredths of a degree. The cap per tick is rounded down, apart for normal frames and for burst frames.
- Whether a frame is idle depends on the frame alone. Someone who falls without turning banks that time, and someone who walks against a wall, presses jump in the air, or throws without a grenade does not.
- A burst frame is spent on every tick that is not idle, also on a jump, a turn on the spot, or a throw alone.
- A plan is checked against the state it is for, because banked time allows faster turns, and only a zone that is up can be kept. With too little banked time, or without a zone to keep, it is refused as a whole.
- Players who give way to each other still spend their burst frames.
- The ghost walk spends banked time like the slice itself, and the core tells how much a plan leaves, how far its next frame may turn, and how much it would bank.
- Rapier's character controller moves the players, with our own capsule shape cast underneath it.
- The collision capsule is the player size shrunk on every side by the 0.02 m skin the controller keeps, so resting positions match the configured dimensions.
- "Inside the field of view" is tested against a circle of `FOV_DEG` across, not the shape of the screen. The corners of the screen do not count, and a little above and below a wide screen does.
- Geometry within 1 cm in front of the anchor does not hide it, because anchors sit on surfaces. Other players never hide an anchor or a target.
- The zone's cone has its tip at the eye and passes through the circle around the anchor. It ends one radius past the anchor. Three points stand for the body of an enemy: the middle, half-way up (0.9 m), the head at `EYE_HEIGHT` (1.6 m), and the chest half-way between those two (1.25 m). An enemy is inside when any of them is, and in line of sight when nothing but air lies between the eye and any of them, which may be another one.
- The shot goes for the first of middle, chest, and head that is in line of sight together with the point 5 cm below it, so that it does not graze the edge of what hides the rest. If there is none like that, it is the first that is in line of sight at all. The aim goes on when that changes. Which of several enemies is the nearest is measured to the middle.
- Of several enemies in the zone, the nearest is shot at. Among equally near ones, it is the one with the lowest player index.
- Ticks that a zone of radius r needs to aim: `AIM_BASE_TICKS + AIM_ZONE_RADIUS_TICKS * (r - min) / (max - min) + AIM_SELF_SPEED_TICKS * own speed / MOVE_SPEED + AIM_OFF_CENTRE_TICKS * angle between the centre of the view and the point of the target's body that is aimed at / (FOV_DEG / 2)`, rounded to the nearest whole tick, half a tick up. The share of the angle is at most 1, as a target may be a little outside the view. The speed is that of the tick at hand, and includes falling and jumping.
- The aim that the playback shows leads from the eye to where a shot would go. It is on the target in every tick in which there is one, also while the zone still aims or the weapon reloads, and on the view otherwise. The ghost walk has no target, so there it is always the view.
- The progress of an aim is a whole number, the ticks in a row that the zone has been on the target before the one at hand, and stands in the state with the target. In a tick that needs N of them, the zone fires if the progress is at least N and the weapon has reloaded. Otherwise the progress grows by one. So if nothing changes, the first shot comes N ticks after the tick in which the zone first picks the target. The first shot is noted in the state, and from then on nothing is needed for this target. The next tick follows from the state and the plans alone, so the aim goes on over the end of a slice if the next plan's zone is on the same player from its first tick on. Someone who respawns is a new target. Reloading and aiming go on side by side.
- The trace tells how far an aim is, from 0 to 255: 0 without a target, 255 from the first shot at a target on, and before that the ticks on the target, the one at hand included, as a share of N + 1, rounded down and at most 254. When the shooter speeds up or turns away, N grows, so it can go down.
- Whether somebody has moved is measured over the whole slice, seen or not, from where they were after its first tick, in a straight line, and height counts. Whoever gets `TRAIL_MIN_DISTANCE` away at any time has moved, also if they come back. Whoever moves less in each slice can creep along unseen. Line of sight is that of a zone: the middle, the chest, or the head of the other, from the eye of the viewer, both where they were after the same tick. Other players do not hide anybody. The tick of a death counts for the one who dies, and not for a viewer who dies.
- Lead is a single step: the target's velocity times the bullet's flight time to where the target is now.
- Within a tick, first all living players turn and throw, then they move, then zones are checked and shots fired, then the bullets already in flight move, then their hits take effect, then the grenades move, and at last those whose fuse has run out go off. A bullet moves for the first time in the tick after its shot. Player order within a tick only decides which bullet counts as fired first.
- Bullets start at the eye, never hit the player who fired them, and hit the configured player size, without the skin. When a wall and a player are equally far, the wall stops the bullet.
- Several bullets that reach one player in the same tick all end there. The first to arrive that takes the last health gets the frag. Between simultaneous ones it is the bullet fired first, and between those fired in the same tick, that of the lower player index.
- A player killed mid-slice stays where it died, even in mid-air, until the slice ends. Respawn is the last step of resolving a slice, so the next planning phase starts from the respawned position; the trace keeps the death.
- Players who respawn together do so in player order, and each counts as a living enemy for the next. Equally far spawn points, and an arena without living enemies, are decided by the lowest spawn index.
- The time left until the next shot carries over to the next slice, except through a respawn.
- A throw is made after the turn and before the step of its tick, from where that tick begins. A grenade moves for the first time in that same tick. In the air, it is on its parabola at the end of every tick.
- A tick of a grenade follows from its position, velocity, and spin before the tick, and from nothing else. The physics engine starts from scratch in every tick, so that a slice boundary changes nothing and a path can be foretold exactly.
- The level has neither friction nor restitution of its own. The grenade's constants are those of every contact.
- A grenade that meets a surface slower than 1 m/s does not bounce.
- A grenade that touches a walkable surface is at rest once it is slower than 0.3 m/s and its own surface turns slower than that. From then on it never moves. That can also happen on a ramp, where it turns round.
- Nothing slows down a perfect ball that rolls. `GRENADE_ROLL_DAMPING` stands in for the uneven shape of a grenade.
- When a grenade hits something, it loses up to a quarter of what is left of that tick.
- The grenade does not take over any speed of its thrower.
- On level ground, a throw lands 31 m from the thrower at most, if it leaves at 34 degrees up, which is a view of 17 degrees. Steeper ones go off in the air before they come down, and so do the farthest ones from high up.
- A blast spreads from 0.3 m above the grenade, or from half-way up to what is above it if that is lower. Someone is shielded when the level is between that point and the centre of their body. Other players shield nobody.
- The distance to a blast is measured to the nearest point between a player's feet and head. The damage is rounded to the nearest integer.
- Blasts of the same tick add up. If they kill, the frag goes to the blast that took the most from the victim. Among equals it is the grenade thrown first, and between those thrown in the same tick, that of the lower player index. A bullet that kills in the same tick comes before all blasts.
- A grenade belongs to its thrower beyond death: it still goes off, scores, and keeps its thrower from the next one.
- If a fuse is longer than the wait for the next grenade, that one comes only after the blast.
- A grenade that leaves the level goes off wherever it is then.
- The ghost walk checks a throw but does not make it. The core tells its path separately.
- Bots only count a throw as worth it if the enemy, standing still, would lose at least 40% of `GRENADE_DAMAGE` more than the bot itself. They aim at eight places on the straight line to the enemy, and up to eight along the way there, each with a flat and a steep pitch if the grenade gets there before it goes off.
- A bot's sidesteps change direction every 30 ticks. Which way it goes first changes every slice, by the slice number and its player index.
- A rusher runs at an enemy in sight until it is 5 m away.
- A bot that sees an enemy knows its health and its view, as every client shows them, but not its banked time, nor how far it has aimed. An enemy counts as seen if a zone could shoot at it: if its middle, chest, or head is in view.
- A grenade at a bot's feet is out of its view unless it looks down.
- A bot's grid keeps players 0.1 m away from what they cannot step onto, and their whole width on the ground, so away from ledges. Only places that can be reached on foot from a spawn point are part of it.
- Whoever sees the head of someone can be shot at by that one as well, as the head is where the eye is. A player behind a low wall still has the better place: only the head shows, which is harder to hit. The adaptive bot looks for places where it sees more than it shows.
- No bot walks to where a grenade that it knows of is going to hurt it. It stands instead. That also goes for its own throw, and for blasts that come in the next slice.
- Bullets that leave the level are removed once no player could be there: beyond the level's bounding box plus a player's height and jump.
- The ghost walk shows whether the zone would be live, but nobody shoots in it. The windows belong to the plan and have to be given with every part of a ghost walk. A part that begins while a zone is up keeps that zone, which is in the state that the part before led to.
