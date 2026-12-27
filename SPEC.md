# Time-Slice FPS: Prototype Spec

Working title: none yet. This spec covers the browser prototype only. Its single purpose is to find out whether the mechanics can be tuned into something fun before a rebuild in a real game engine.

## 1. Concept

A multiplayer first-person shooter played in simultaneous turns. Every player plans one short slice of game time (1 second to start), then all plans resolve at once. Nobody aims and clicks at enemies. Instead each player marks a zone to watch, and their character fires automatically at any enemy who enters it.

Goals:

- Positioning and prediction decide fights, not reaction speed. Playable at any age.
- Latency has no effect on outcomes, because all plans are locked before anything resolves.
- Fully deterministic, so any match can be recorded and replayed exactly (Quake demos are the reference). Recording is not built yet (section 9.6).

## 2. Core loop

A match is a sequence of slices. Each slice has two phases.

```mermaid
flowchart LR
  P[Planning phase<br/>up to 10 s wall clock] -->|all Ready, or timer expires| R[Server resolves slice]
  R --> A[Action phase<br/>1 s game time, shown at 0.5x]
  A --> P
```

### 2.1 Planning phase

- The world is frozen at the end of the previous slice.
- Each player ghost-walks their next slice: they control a preview of themselves with normal FPS controls, and a time budget drains as they act.
- Each player places one overwatch zone (section 4), or throws a grenade instead (section 5.1).
- The phase ends when every player has pressed Ready, or when `PLANNING_SECONDS` runs out, whichever comes first.
- The client sends its draft plan to the server when it has changed, at most every 100 ms. It stops 200 ms before the server's timer expires, so that the last draft arrives in time. If the timer expires before a player presses Ready, the server uses their latest draft as it stands. Unplanned time is spent standing still.
- The player can re-watch the previous action phase at any point during planning. The planning timer keeps running.

What a player sees while planning (enemies out of sight are not hidden yet, see section 13):

- Enemies in line of sight, frozen where the last slice ended, each with an indicator of the direction and speed they were moving at that moment.
- Bullets and grenades, frozen (section 5).
- Nothing about any other player's plan.

### 2.2 Action phase

- The server resolves all plans together on a fixed timestep and sends each player the result.
- Each client plays the result back in first person at `PLAYBACK_SPEED` (0.5x, so a 1 s slice takes 2 s to watch).
- When playback finishes, the next planning phase begins.

### 2.3 Time budget

The budget is the slice itself: `ACTION_SECONDS` of game time.

- Moving advances the clock.
- Turning advances the clock, limited by a maximum turn rate (`TURN_RATE_DEG_PER_S`, 360 to start). Moving and turning overlap: 0.5 s of walking allows up to 0.5 s worth of turning at no extra cost. Turning on the spot spends time by itself: the cost is the angle turned divided by the turn rate, however fast or slowly the mouse moved.
- Holding the Wait key advances the clock with no movement, for plans such as "hold, then step out".
- Being in the air advances the clock without any input. Only a slice that begins in mid-air stays frozen until the first input.
- Time reserved for the overwatch zone or for a throw is unavailable for movement (sections 4.2 and 5.1).
- Any time left at the end is spent standing still.

A large, prominent budget bar is always on screen during planning. It is drawn as a timeline of the slice, with segments for movement, standing turns, waiting, time in the air, unspent time, and the reservation of the zone or the throw. The timeline design must leave room for later actions that block firing, such as reloading and weapon switching.

## 3. Controls

Desktop browser, mouse and keyboard, pointer lock. The first click on the view only captures the mouse. Escape releases it.

| Input | Planning phase | Action phase |
| --- | --- | --- |
| W A S D | Move the ghost; drains budget | None |
| Mouse | Turn the ghost's view; drains budget at the turn-rate cap | None (view follows the planned path) |
| Space | Jump | None |
| F (hold) | Wait: advance the clock without moving | None |
| Left click | Place the overwatch zone anchor on the world point under the crosshair | None |
| Mouse wheel | Resize the zone; larger reserves more budget | None |
| Right click | Remove the zone or the throw | None |
| G | Throw a grenade where the view points, in place of a zone (section 5.1); pressing again cancels the throw | None |
| E | Re-use the previous slice's zone, anchor and size, if the anchor is visible from the ghost and there is budget left for it | None |
| R | Rewind the ghost to the start of the slice and clear the plan | None |
| Enter | Ready (locks the plan; pressing again unlocks while the phase is open) | None |
| V | Re-watch the previous action phase | Restart playback |
| Tab (hold) | Scoreboard, in rooms only | Scoreboard, in rooms only |
| ` (backquote) | Tuning panel, in the sandbox only | Tuning panel, in the sandbox only |

The rules only need a control for the throw. Which key it is, G to start, is the client's choice.

## 4. Overwatch zone

### 4.1 Behaviour

The starting variant is world-anchored:

- The player marks a point in the world. A cone runs from the player's eye to a circle around that point.
- During the action phase the zone is live whenever the anchor is inside the player's field of view and not blocked by level geometry. It follows the anchor as the player moves and turns.
- When an enemy is inside the live cone and in line of sight, the player fires automatically at the weapon's fire rate.
- The zone lasts one slice. Carrying it over costs one key press (E), not nothing, so that holding a position is a choice made every slice.

Two other variants are to be selected by a constant `ZONE_MODE`, so they can be compared in playtests. They are not built yet, and neither is the constant: every zone is world-anchored.

| `ZONE_MODE` | Behaviour |
| --- | --- |
| `world_anchored` (default) | As above |
| `screen_fixed` (not built yet) | The circle is fixed to the screen and sweeps with the view for the whole slice |
| `after_move` (not built yet) | The zone only becomes live once the player has stopped moving |

### 4.2 The trade-off

Movement is sacrificed for shooting. The zone radius is paid for with budget:

- A zone of radius r reserves a share of the slice, from `ZONE_MIN_RADIUS` (costs nothing) up to `ZONE_MAX_RADIUS` (costs `ZONE_MAX_RESERVE_FRACTION` of the slice).
- Reserved time cannot be used to move or turn.

### 4.3 Accuracy

A shooter who stands still with the target in the centre of the view hits where they aim: the spread cone has no width. It widens with:

- the shooter's own speed at the moment of firing,
- the angle between the centre of the shooter's view and the target (shooting at something in the corner of your eye is less accurate),
- optionally, the target's speed and the zone radius (larger is less accurate). Both are off to start (`SPREAD_TARGET_SPEED_DEG = 0`, `SPREAD_ZONE_RADIUS_DEG = 0`) and exist to be tried.

A seeded random roll picks the shot's deviation inside that cone. All randomness comes from one generator seeded per match on the server. The spread constants describe the one weapon there is; other weapons would bring their own.

## 5. Bullets and damage

- Bullets are entities in the world, not hitscan. They travel at `BULLET_SPEED`, obey the same fixed timestep as everything else, and hit whatever they physically reach.
- A bullet still in flight when a slice ends stays in the world, frozen, and continues in the next slice. Players can see frozen bullets while planning.
- Shots are aimed at the target's position with lead for its current velocity, then deviated by the spread roll. A shot hits or misses because of where the bullet goes.
- If two players enter each other's zones in the same slice, both fire. Mutual kills are possible. A player killed mid-slice stops firing; bullets already in flight continue.
- One weapon: a submachine gun. Unlimited ammunition, no reloading.
- `PLAYER_HEALTH` 100, `BULLET_DAMAGE` 20: five hits to kill.

### 5.1 Grenades

- A plan places a zone, or throws a grenade at a target point, or neither. Never both.
- A throw reserves `GRENADE_RESERVE_FRACTION` of the slice, taken from the end like a zone's reservation.
- The grenade leaves the thrower's eye as the slice begins, with the least speed that reaches the target. That is a lob at 45 degrees plus half the elevation of the target, which comes down steeply. `GRENADE_SPEED` is the most a player can throw: a target that needs more gets the 45 degree throw at that speed towards it.
- It is a ball of `GRENADE_BODY_RADIUS` and a rigid body of the physics engine: it flies under `GRAVITY`, collides with the level with `GRENADE_RESTITUTION` and `GRENADE_FRICTION`, spins, and rolls. On a walkable surface it stays where it is once it has all but stopped. Players do not stop it.
- The client picks as target the first surface that the current view direction meets from where the player's eye was when the slice began, because the throw happens there. Once the ghost has walked, that is not the point under the crosshair on screen.
- The target is where the arc leads, not where the grenade ends up. In the open it bounces and rolls on for a few metres. Walls and furniture stop it.
- It goes off `GRENADE_FUSE_TICKS` after the start of the slice of the throw, which is half a second into the next one. Everyone sees it, frozen, during the planning phase in between.
- The blast hurts every living player within `GRENADE_RADIUS` whom the level does not shield, the thrower included: `GRENADE_DAMAGE` at the grenade, falling evenly to nothing at the radius.
- Each player has one grenade. The next one comes `GRENADE_COOLDOWN_TICKS` after the blast, whether or not the player died in between. A throw without a grenade is ignored, and still costs its reservation.
- Nothing about a grenade is random. While planning, the client can show the whole path of a throw up to the blast.

## 6. Match rules, win and lose

- Free-for-all deathmatch, 2 to 6 players, Quake deathmatch rules.
- A kill scores one frag for the shooter or thrower. A death by one's own grenade costs one frag.
- A death by falling out of the level is to cost one frag as well. This is not built yet: nothing checks for a fall, and both levels are walled in.
- A dead player respawns at the start of the next slice with full health, at the spawn point farthest from all living enemies (chosen deterministically).
- The match lasts `MATCH_SECONDS` (600) of wall-clock time and ends at the first slice boundary after that.
- Win: the most frags when the match ends. A tie for first is a shared win. Everyone else loses.
- No anti-turtling rule to start. Whether turtling happens is one of the things the playtest is meant to show.
- A player who disconnects stays in the world, standing still, until they reconnect or the match ends. Their slot in the room is kept.

## 7. Level

- Two hand-built greybox levels:
  - `office01`: one floor of offices around a hall with cubicles, with doorways, full-height walls, and partitions low enough to throw over. Matches are played here.
  - `arena01`: two floors, ramps, cover, and jumping. Quake's DM1 is the reference for layout and flow. The sandbox plays here, and so do all golden demos but the one with bots, which plays in the office.
- Each is defined in a data file, with a global `ARENA_SCALE` so the overall size can be tuned without editing the level. The right size is unknown.
- Players are to use one simple rigged model with idle, run, jump, fire, and death animations, tinted per player. Bare capsules make the action phase too hard to read. The model is not built yet: a player is a tinted capsule with a visor, a name, and a health bar.

### 7.1 Bots

Bots take the place of players. The simulation core computes a bot's plan from the world state at the start of the slice and its style, and the plan is then treated like anyone's. The same state and style always give the same plan. Bots know the whole state, as every client does so far.

What a bot does with an enemy in sight, unless the table says otherwise:

| Style | Behaviour |
| --- | --- |
| Camper | Never walks. Watches a large zone: an enemy in sight, or else the farthest visible place on the way to the nearest one |
| Rusher | Runs at the enemy all slice with the smallest zone, and sidesteps when it is close |
| Strafer | Walks sideways for all the time the zone leaves while it faces the enemy, with a small zone |
| Peeker | Walks for the first half of what the zone leaves, then stands, with a medium zone |
| Sieger | Throws its grenade at an enemy when neither sees the other and the blast is going to hurt it enough. A peeker otherwise |

With no enemy in sight, every style but the camper walks towards the nearest one for all the time its zone leaves, and watches the farthest place on the way that it will see from where it ends up. A sieger that throws stands still.

Every bot, the camper included, runs from a grenade that would reach it, towards shelter or as far away as there is time for. Bots find their way on a grid over one floor, so they walk badly in levels with ramps and decks.

## 8. Tunable constants

Every value below lives in one config file, `server/config/config.exs`, under its name in lower case. Changing a value must not require touching code.

The first table is passed into the simulation at match start. The second belongs to the rooms and the client, and the simulation never sees it. Demos are to store what they were played with (not built yet).

| Constant | Start value | Meaning |
| --- | --- | --- |
| `ACTION_SECONDS` | 1.0 | Game time per slice |
| `TICK_RATE` | 60 | Simulation steps per second of game time |
| `TURN_RATE_DEG_PER_S` | 360 | Maximum view turn rate |
| `MOVE_SPEED` | 7 m/s | Run speed |
| `JUMP_VELOCITY`, `GRAVITY` | 6 m/s, 20 m/s² | Jump arc |
| `ARENA_SCALE` | 1.0 | Multiplier on level dimensions |
| `PLAYER_RADIUS`, `PLAYER_HEIGHT` | 0.4 m, 1.8 m | Size of a player |
| `STEP_HEIGHT` | 0.3 m | Highest step that a player walks up without jumping |
| `MAX_SLOPE_DEG` | 45 | Steepest surface that a player can walk on, and a grenade can rest on |
| `ZONE_MODE` | `world_anchored` | Zone variant (section 4.1). Not built yet, so not in the config |
| `ZONE_MIN_RADIUS`, `ZONE_MAX_RADIUS` | 0.5 m, 4 m | Zone size range at the anchor |
| `ZONE_MAX_RESERVE_FRACTION` | 0.8 | Share of the slice the largest zone reserves |
| `SPREAD_BASE_DEG` | 0 | Spread when standing still with the target in the centre of the view |
| `SPREAD_SELF_SPEED_DEG` | 3 | Spread added for a shooter running at `MOVE_SPEED` |
| `SPREAD_OFF_CENTRE_DEG` | 3 | Spread added for a target at the edge of the view |
| `SPREAD_TARGET_SPEED_DEG` | 0 | Spread added for a target running at `MOVE_SPEED` |
| `SPREAD_ZONE_RADIUS_DEG` | 0 | Spread added for the largest zone |
| `FIRE_INTERVAL_TICKS` | 6 | Ticks between shots (10 shots per second) |
| `BULLET_SPEED` | 200 m/s | Bullet travel speed |
| `BULLET_DAMAGE` | 20 | Damage per hit |
| `PLAYER_HEALTH` | 100 | Starting health |
| `GRENADE_SPEED` | 18 m/s | Highest speed at which a grenade leaves the hand; a throw is only as fast as its target needs |
| `GRENADE_BODY_RADIUS` | 0.05 m | Radius of the ball that a grenade is, from 0.01 m to the player's radius |
| `GRENADE_RESTITUTION` | 0.2 | Share of its speed into a surface with which a grenade bounces off it |
| `GRENADE_FRICTION` | 2 | Coefficient of friction between a grenade and the level |
| `GRENADE_ROLL_DAMPING` | 20 | Rate per second at which a grenade loses its spin, which slows it down when it rolls |
| `GRENADE_RADIUS` | 6 m | Distance from the grenade at which its blast ends |
| `GRENADE_DAMAGE` | 100 | Damage at the grenade itself |
| `GRENADE_FUSE_TICKS` | 90 | Ticks from the start of the slice of the throw to the blast |
| `GRENADE_COOLDOWN_TICKS` | 240 | Ticks from the blast until its owner has the next grenade |
| `GRENADE_RESERVE_FRACTION` | 0.6 | Share of the slice that a throw reserves |
| `EYE_HEIGHT` | 1.6 m | From the feet to the eye, which sees, shoots, and carries the camera |
| `FOV_DEG` | 90 | Horizontal field of view, which also decides whether a zone is live |

| Constant | Start value | Meaning |
| --- | --- | --- |
| `PLANNING_SECONDS` | 10 | Upper bound on the planning phase |
| `MATCH_SECONDS` | 600 | Wall-clock match length |
| `PLAYBACK_SPEED` | 0.5 | Speed of action-phase playback |
| `MIN_PLAYERS`, `MAX_PLAYERS` | 2, 6 | Players that a match needs, and room capacity, bots included |
| `EMPTY_ROOM_TTL_SECONDS` | 300 | How long a room stays open with no human connected |
| `MAP` | `office01` | Level that rooms play (section 7) |
| `MOUSE_SENSITIVITY_CDEG_PER_PX` | 10 | Hundredths of a degree turned per pixel of mouse movement |
| `ZONE_RESIZE_STEP_M` | 0.25 m | What one step of the mouse wheel adds to the radius of a zone |

## 9. Technical shape

### 9.1 Simulation core

- Written in Rust, compiled to a single WASM module.
- The same binary runs in two places: in Elixir through Wasmex, where it is the authority, and in the browser, where it drives the ghost-walk preview and is to drive demo playback. One binary means the preview and the server result cannot drift apart.
- Fixed timestep, no wall-clock input, no host randomness. Trigonometry comes from `libm`, compiled into the module, not from the host.
- Collision, character movement, ray casts and the motion of grenades use Rapier (with its `enhanced-determinism` feature), owned by the Rust core. The slice loop, the budget, and the rules are our code. So is the shape cast of the player's capsule, because Rapier's own is not precise enough next to large floors.
- Input: the config, the map, and the seed once per match, then for each slice the world state and each player's plan. A plan is one input frame per tick (move direction, view delta, jump) plus the zone or the throw. Waiting is a frame without any of them.
- Output: the new world state, a per-tick trace for playback, and a state hash.

### 9.2 Server

- Elixir and Phoenix, following the conventions used in `~/Sites/code/super_api`: tasks in a justfile, Biome for JavaScript, domain logic in contexts reached only through their top-level module, no compile-time xref cycles, no renamed aliases. Tool versions are pinned in Docker images, and mise pins only `just`.
- One process per room under a dynamic supervisor, registered by room id. It owns the phase timers, the plans, and the world state. The seed goes into the world state at match start and is not kept apart; demos will need it.
- Clients connect over Phoenix Channels.
- No database. Rooms live in memory. Demos are to be written to disk (not built yet).

### 9.3 Anti-cheat

- The server is the only authority. The only thing clients submit that affects the game is a plan. The server validates each plan against the budget and turn-rate rules before resolving.
- No client receives another player's plan.
- Each client is to receive a trace filtered to what its player could see: enemy positions are included only for the ticks where that enemy was in line of sight. This rules out wallhacks. It is not built yet: every client receives everything.

### 9.4 Client

- Three.js for rendering.
- Planning runs the WASM module locally for the ghost walk. The action phase plays back the trace sent by the server.

### 9.5 Rooms

- A room is created at `/r/<uuid>` and shared by link. No accounts; a player enters a display name.
- `robots.txt` disallows everything, and every response is to carry a noindex header. Pages and API responses do; `/health/live` and static files do not yet.

### 9.6 Demos

Not built yet. Only the golden demos exist, which test the simulation (`server/priv/sim_fixtures/golden.json`).

- A demo is the config, map id, seed, and every player's plan for every slice, plus the server's state hash per slice.
- Every match is recorded and saved when it ends.
- A demo page lists all finished matches. It sits behind a shared secret set in the server environment, since it exposes every room's games.
- The viewer re-simulates the match in the browser with the WASM module and checks each slice against the stored hash. It offers slice-by-slice scrubbing, variable speed, a free camera, and following any player's first-person view.

## 10. Out of scope

- Accounts, login, persistence of player identity, statistics.
- Matchmaking and a public room list.
- More than one gun, weapon switching, pickups, armour.
- Ammunition and reloading.
- Sound and music.
- Art beyond greybox geometry and one basic animated player model.
- Teams and any mode other than free-for-all deathmatch.
- Bots that learn, plan together, or have a difficulty setting.
- Touch, mobile, and gamepad controls.
- Spectating a live match.
- Choosing the map of a room, and any map editor.
- The real-engine version.

## 11. Smallest version that tests whether it is fun

The test: up to six people join a room by link and play a full 10-minute match. Afterwards the designer reads their feedback, watches the demo, and plays it himself. There is no numeric pass mark; the judgement is the designer's. The build has to make that judgement possible, which means it needs the full loop, readable playback, tunable constants, and demo review. It does not need anything in section 10.

Build order, riskiest first. Each step is usable for testing before the next begins. The status is in brackets.

1. **Single-player sandbox.** [Done] Rust core and WASM build, the greybox arena, ghost walk with the budget timeline, zone placement, and local resolve against stationary and scripted moving dummies. This answers the first question (is planning a slice in first person pleasant?) with no networking at all. If this step does not feel good, stop and rework it before building anything else.
2. **Networked loop.** [Done, except filtered traces] Phoenix rooms, channels, phase timers, server-side resolve through Wasmex, plan validation, filtered traces, action-phase playback, re-watch.
3. **Deathmatch rules.** [Done, except the frag for falling out of the level] Health, bullets, frags, respawn, scoreboard, match timer, end screen.
4. **Demos.** [Not started] Recording, the protected list page, the viewer.
5. **Readability pass.** [Partly done: velocity arrows, tracers, and hit and kill markers, but no model and no animations] Player model and animations, velocity indicators, bullet tracers, hit and death feedback.
6. **Zone variants.** [Not started] `screen_fixed` and `after_move`, selectable per room.

Three more things are built that are no step of their own:

- **Grenades** (section 5.1) belong to step 3, as an answer to camping.
- **Bots** (section 7.1) belong to steps 2 and 3. They let one person play a match, and show how rules and constants work out before people play.
- **The office map** (section 7) belongs to step 3. Its cover keeps a standing shooter from dominating as on the arena, at least between bots (section 12).

A playtest needs steps 1 to 5. Step 6 follows the first playtest.

## 12. Risks and open questions

Numbers here come from matches between bots. They compare rules and levels, and do not say how people play.

- **Very little game time per match.** With 10 s of planning and 2 s of playback, a 10-minute match is 50 to 100 slices, which is 50 to 100 seconds of game time. At five hits per kill, scores may be very low: two bots in the office make about 16 kills in 80 slices, which may be too slow. The levers are `PLANNING_SECONDS`, `ACTION_SECONDS`, `MATCH_SECONDS`, `BULLET_DAMAGE`, `ARENA_SCALE`, and the level. Check this in the first playtest.
- **Turtling.** Standing still buys the largest zone and exact aim, and a zone can be re-used with one key. Between bots, a standing shooter dominated on the open arena. The office with its cover brought camper against rusher from about 165:22 frags to about 76:67. Grenades are the other answer so far. If camping still dominates between people, the candidates are a slice limit on re-use, an objective, or an accuracy penalty on large zones, which exists as `SPREAD_ZONE_RADIUS_DEG` and is off.
- **Grenade timing.** A grenade that goes off at the end of the slice after the throw never killed a bot, as everyone has a whole slice to get away. That is why the fuse ends half a second into that slice. Whether that is enough against people, or too much, is unknown.
- **What bots cannot show.** They see the whole state and find their way on one floor only. So they say nothing about surprise, about hiding, or about levels with several floors.
- **No hidden information.** Every client receives the full state and trace until traces are filtered. A modified client sees everyone, so playtests need players who trust each other.
- **Zone mode.** Which of the three variants is fun is unknown. World-anchored is the starting guess, and the only one built.
- **Planning load.** Ten seconds to ghost-walk, place a zone, and press Ready may be too tight for new players or too slow for experienced ones.
- **Reading the action phase.** One second of action seen once at half speed may not be enough to understand what happened, even with re-watch.
- **Level size.** Unknown; tied to move speed and slice length.
- **Six players.** A single slow player sets the pace for the room up to the timer.

## 13. Decisions made while writing this spec

These were not asked in the interview. Each is a starting position and can be changed.

- A Wait key exists, so a player can delay movement inside a slice.
- Zone radius is paid for by reserving budget, as the concrete form of "sacrifice movement for shooting".
- The zone expires each slice and can be re-used with one key.
- The hit-or-miss roll is a spread deviation applied to a physical bullet, which reconciles the seeded roll with bullets as entities.
- Pitch and yaw share one turn-rate cap.
- Respawn is at the start of the next slice, at the spawn point farthest from enemies.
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
- There is no hidden information yet. Every client receives the whole world and the full trace, so sections 2.1 and 9.3 are the target there. Nobody receives another player's plan.
- Also not built yet, and the target where this spec describes them: the zone variants and `ZONE_MODE` (4.1), the frag lost by falling out of the level (6), the player model (7), the noindex header on every response (9.5), and demos (9.6).
- Players block each other and never push. Within a tick everyone moves against the others as they stood before it. If two living players then overlap, both give way: they lose their walk for that tick, then their jump if that is not enough, and at last stay where they were, without their vertical speed. So players who walk into each other stop less than a step apart, in mid-air they fall, and the result does not depend on player order.
- The dead block nobody. Players can stand on each other.
- The ghost walk is blocked by the other players where they stood when the slice began, so the action can go differently.
- Full air control, no inertia.
- View deltas are integers in hundredths of a degree.
- Rapier's character controller moves the players, with our own capsule shape cast underneath it.
- The collision capsule is the player size shrunk on every side by the 0.02 m skin the controller keeps, so resting positions match the configured dimensions.
- Reserved ticks for a zone of radius r: `ACTION_SECONDS * TICK_RATE * ZONE_MAX_RESERVE_FRACTION * (r - min) / (max - min)`, rounded to the nearest tick. A throw reserves `ACTION_SECONDS * TICK_RATE * GRENADE_RESERVE_FRACTION`, rounded in the same way, which is 36 ticks to start. They are taken from the end of the slice. A plan with more frames than are left is refused.
- "Inside the field of view" is tested against a circle of `FOV_DEG` across, not the shape of the screen. The corners of the screen do not count, and a little above and below a wide screen does.
- Geometry within 1 cm in front of the anchor does not hide it, because anchors sit on surfaces. Other players never hide an anchor or a target.
- The zone's cone has its tip at the eye and passes through the circle around the anchor. It ends one radius past the anchor. An enemy is inside when the centre of its body is, and in line of sight when nothing but air lies between the eye and that centre.
- Of several enemies in the zone, the nearest is shot at. Among equally near ones, it is the one with the lowest player index.
- Half-angle of the spread cone, in degrees: `SPREAD_BASE_DEG + SPREAD_SELF_SPEED_DEG * own speed / MOVE_SPEED + SPREAD_OFF_CENTRE_DEG * angle between the centre of the view and the centre of the target's body / (FOV_DEG / 2) + SPREAD_TARGET_SPEED_DEG * target speed / MOVE_SPEED + SPREAD_ZONE_RADIUS_DEG * (r - min) / (max - min)`, at most 180. Speeds include falling and jumping. Shots are spread evenly over the cone's disc.
- Lead is a single step: the target's velocity times the bullet's flight time to where the target is now.
- Within a tick, first all living players move, then zones are checked and shots fired, then the bullets already in flight move, then their hits take effect, then the grenades move, and at last those whose fuse has run out go off. A bullet moves for the first time in the tick after its shot. Player order within a tick only decides which shot gets which random numbers.
- Bullets start at the eye, never hit the player who fired them, and hit the configured player size, without the skin. When a wall and a player are equally far, the wall stops the bullet.
- Several bullets that reach one player in the same tick all end there. The first to arrive that takes the last health gets the frag. Between simultaneous ones it is the bullet fired first, and between those fired in the same tick, that of the lower player index.
- A player killed mid-slice stays where it died, even in mid-air, until the slice ends. Respawn is the last step of resolving a slice, so the next planning phase starts from the respawned position; the trace keeps the death.
- Players who respawn together do so in player order, and each counts as a living enemy for the next. Equally far spawn points, and an arena without living enemies, are decided by the lowest spawn index.
- The time left until the next shot carries over to the next slice, except through a respawn.
- A grenade moves for the first time in the tick that begins with its throw. In the air, it is on its parabola at the end of every tick.
- A tick of a grenade follows from its position, velocity, and spin before the tick, and from nothing else. The physics engine starts from scratch in every tick, so that a slice boundary changes nothing and a path can be foretold exactly.
- The level has neither friction nor restitution of its own. The grenade's constants are those of every contact.
- A grenade that meets a surface slower than 1 m/s does not bounce.
- A grenade that touches a walkable surface is at rest once it is slower than 0.3 m/s and its own surface turns slower than that. From then on it never moves. That can also happen on a ramp, where it turns round.
- Nothing slows down a perfect ball that rolls. `GRENADE_ROLL_DAMPING` stands in for the uneven shape of a grenade.
- When a grenade hits something, it loses up to a quarter of what is left of that tick.
- A target right above the eye gets a throw straight up, with `GRENADE_SPEED` if it is out of reach. At a target right below, or at the eye itself, the grenade just drops.
- On level ground, `GRENADE_SPEED` reaches 17.7 m from the thrower, and every throw lands before its fuse runs out. From high up, the farthest ones can go off in the air.
- A blast spreads from 0.3 m above the grenade, or from half-way up to what is above it if that is lower. Someone is shielded when the level is between that point and the centre of their body. Other players shield nobody.
- The distance to a blast is measured to the nearest point between a player's feet and head. The damage is rounded to the nearest integer.
- Blasts of the same tick add up. If they kill, the frag goes to the blast that took the most from the victim. Among equals it is the grenade thrown first, and between those thrown in the same slice, that of the lower player index. A bullet that kills in the same tick comes before all blasts.
- A grenade belongs to its thrower beyond death: it still goes off, scores, and cools down.
- A grenade that leaves the level goes off wherever it is then.
- The ghost walk checks a throw but does not make it. The core tells its path separately.
- Bots only count a throw as worth it if the enemy, standing still, would lose at least 40% of `GRENADE_DAMAGE` more than the bot itself. They try ten places on and above the straight line to the enemy, and up to ten along the way there.
- A bot's sidesteps change direction every slice, by the slice number and its player index.
- Bullets that leave the level are removed once no player could be there: beyond the level's bounding box plus a player's height and jump.
- The ghost walk shows whether the zone would be live, but nobody shoots in it. The zone belongs to the plan and has to be given with every part of a ghost walk.
