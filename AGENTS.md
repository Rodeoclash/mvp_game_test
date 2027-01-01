# Repository Guidelines

> **State of the repo.** These exist:
>
> - the simulation core: movement, bursts from banked time, players blocking each other, the world-anchored overwatch zone, bullets, grenades, damage, respawn, and the plans of bots in seven styles
> - its Elixir and browser wrappers, and a page that compares the two (`/selfcheck`)
> - a single-player sandbox with a tuning panel (`/sandbox`)
> - multiplayer rooms (`/r/<uuid>`): lobby, choice of the map, bots, networked slice loop, scoreboard, end of the match, reconnect
> - demos: a recording of every match, and a page to download them (`/demos`)
> - four maps: rooms play `office02`, `office01`, or `campus01`, the sandbox plays `arena01`
> - spawning by side, and marks for an objective room and two extraction areas, on `office02`
> - a tool that plays bots against each other (`just selfplay`), and one that compares people and bots in recorded matches (`just demostats`)
> - the test suites, the production image, and the workflows that deploy it and roll it back
>
> These do not:
>
> - teams and the flag that `office02` is made for: it is played as a deathmatch, and no rule reads its marks
> - the zone variants `screen_fixed` and `after_move`, and the constant `ZONE_MODE`
> - trace filtering: every client receives the full state and trace
> - the frag lost by falling out of the level: nothing checks for a fall, and all maps are walled in
> - the viewer of match demos
> - the rigged player model and its animations: players are tinted capsules
> - the noindex header on `/health/live` and on static files
>
> Text below about those parts is the agreed target, taken from `SPEC.md`. Update this file when reality differs.

## Project Overview

A browser prototype of a simultaneous-turn first-person shooter. Players plan a 1.5 s "slice" of game time, all plans resolve at once, and characters fire automatically at enemies entering a player-placed overwatch zone. The prototype exists to find out whether the mechanics can be tuned into something fun before a rebuild in a real engine.

`SPEC.md` is the source of truth for rules, controls, constants, scope, and build order. Read it before any gameplay work. Section 10 lists what is out of scope; do not build those things. Section 11 gives the build order and how far it has got. Section 12 holds the open risks and what bot matches have shown so far.

## Architecture & Data Flow

Three parts, one authority:

| Part | Tech | Role |
| --- | --- | --- |
| Simulation core | Rust with Rapier, compiled to one WASM module | All game rules: movement, zones, bullets, grenades, damage, respawn. Also plans for bots. Pure and deterministic |
| Server | Elixir, Phoenix Channels, Wasmex | Rooms, phase timers, plan validation, authoritative resolve, demo recording; per-player trace filtering (target) |
| Client | TypeScript, Three.js, the same WASM module | Rendering, input, ghost-walk preview, trace playback; demo viewer (target) |

The flow of a match, one slice of it in full:

```mermaid
sequenceDiagram
  participant C as Client (TS + WASM)
  participant S as Room process (Elixir)
  participant W as Sim (WASM via Wasmex)
  S->>W: at match start only: config and map, then the seed
  W-->>S: initial world state
  Note over C: Planning: ghost walk runs locally in WASM
  C->>S: plan draft (after changes, at most every 100 ms), then Ready
  Note over S: all Ready or PLANNING_SECONDS elapsed
  S->>W: world state, trace of the slice before, and its memory, for each bot
  W-->>S: the bot's plan and its new memory
  S->>W: world state, all plans
  W-->>S: new world state, per-tick trace, state hash
  S-->>C: trace filtered to what this player could see (target, unfiltered today)
  Note over C: Action: play trace at PLAYBACK_SPEED
  S->>S: append slice (plans + hash) to the demo, written when the match ends
```

Architectural rules that must hold:

- **One binary.** The server and the browser load the same `.wasm` file. Never reimplement a game rule in Elixir or TypeScript; add it to the Rust core and call it.
- **Determinism.** The core takes no wall-clock time and no host randomness. Fixed timestep (`TICK_RATE`). All randomness comes from one generator seeded per match. Trigonometry comes from `libm`, compiled into the module, not from the host. Iterate collections in a defined order.
- **Server authority.** The only thing a client sends that affects the game is its plan. The rest is about the room: `ready`, `set_map`, `add_bot`, `remove_bot`, and `leave`. The server validates each plan (budget, turn rate) before resolving, against the state that its slice starts from and the player's slot, because banked time allows faster turns. No client ever receives another player's plan. Traces are to include an enemy only for ticks where it was in line of sight; that filter belongs in `payload_for/2` in `server/lib/fps_game/rooms/room.ex`, which today returns everything. Room messages go to each player separately, never over PubSub, and the client looks players up by slot and tolerates missing ones, so that the filter can be added.
- **Plans, not positions.** A plan is a list of input frames (forward, strafe, jump, throw, yaw and pitch delta) and at most one event of its zone: place one, or drop the one that is up, as a certain tick begins. Every frame takes one tick. Its turn is capped, whatever else it does. A frame of zeros is waiting; only the client's controls know a wait key. A plan has at most as many frames as the slice has ticks. The event has to be in a tick of the slice, before or after the last frame. After placing a zone only idle frames may follow, or the plan is refused (`plan_acts_after_zone`). At most one frame throws. The grenade leaves at `grenade_speed` along the view at that point of the plan, but above the horizon at `grenade_pitch_scale` times its pitch, so only the pitch decides how far it goes. Never work out that direction in a host: `sim_grenade_path` shows it. A plan can have a zone and a throw. A demo is config + map id + seed + all plans, plus a state hash per slice for checking.
- **Banked time is the core's.** Ticks that a slice leaves idle, without a zone up, are banked in the state (`banked` of a player), and that many of the next plan's frames that are not idle are burst frames, which walk and turn `burst_factor` times as fast. Only a frame of zeros is idle, so one that only turns or throws spends banked time and is not banked. `sim_burst` tells a host what a plan leaves, how far its next frame may turn, and what it banks. Never compute any of that in a host. `sim_turn_cap` is only the cap outside a burst.
- **What shows of a player is the core's.** `combat::visible_point` decides whether a zone sees somebody, and which point of the body it aims at. Bots see by the same rule. Never test a line to the middle of a body only. `Cone::touches_body` decides whether somebody is in the zone: anyone of whom any part is inside the ring as seen from the eye, at any distance, so draw the ring as that cone. `sim/src/from_above.rs` sweeps the maps for people in the ring who are not shot at.
- **The arming of a zone is the core's.** A zone fires only once it is armed: `aim_base_ticks` after it was placed, and later for one that looks wide and for one far away (`Config::arm_ticks`). One that is placed while another is up arms sooner, by the angle between the two and by how much wider it is (`zone::place`), and begins with an age above 0. From then on it fires at once at whoever is in it. Nothing counts how long somebody has been in it. The arm time is fixed when the zone is placed, and stands in the state with the age of the zone (`watch` of a player), so arming goes on over a slice boundary. The trace says how far it is (`arm_progress`), and points at a target from the first tick in which there is one. `sim_arm_ticks` tells a host how long a certain zone takes if a player places it from where it is in a state. Never compute that in a host.
- **A zone lasts until its owner acts.** The zone that is up is in the state (`watch` of a player), and stays over slice boundaries while the plans only wait. The first frame that is not a frame of zeros takes it down by itself. If that only turns, the ghost's state keeps the zone as `lowered`, so that the next zone of the slice still arms as a re-aim. It is down all the same, and the end of the slice forgets it. The event that drops it is for whoever wants to wait without it, because nothing is banked while it is up. So an empty plan holds an angle, and is not the same as doing nothing without a zone. An event of a plan whose tick is at most its number of frames is in the state that a preview gives back. Go on from there with frames alone. The state does not tell whether a zone was placed in this slice, so a preview of a later part that acts takes it down, where the whole plan is refused: the client has to refuse such input itself.
- **The wait for the next grenade is the core's.** A player can throw again two slices after the slice of the throw (`grenade_cooldown_slices`): thrown in slice N, the next throw is possible in slice N+3. Until then the grenade stays listed in the state, also after its blast, with `wait`, the slices that still have to end. A throw without a grenade is valid and ignored.
- **Bots are the core's.** The core computes a bot's plan from the state its slice starts from, the trace of the slice before, the bot's style, and its memory (`FpsGame.Sim.bot_plan/6`). The same state, trace, player, style, and memory always give the same plan and the same new memory. The room passes in the trace whole, empty in the first slice of a match, and the core takes from it only what a player is shown. The room passes the plan on and keeps the memory for the next slice, in `bot_memories` of the match, so it is gone when the match ends. Bots of every style have a memory, never an empty one. It is opaque: never look inside or change it.
- **Trails are the core's.** `sim_trails` (`sim/src/trail.rs`) decides what a player gets to know of where the others went in the slice before: of those who moved, the ticks in which the player had them in line of sight, in pieces that must never be joined. No trail means that somebody stood still or was not in sight, so never conclude from it that somebody is still there. The client draws exactly that, and bots are given exactly that. Never derive a trail from the trace in a host.
- **Bots see what is in front of them.** A bot acts on what `bot::view` leaves of the state: whoever and whatever is within 45 degrees of its view and in line of sight as its slice starts, itself, its own grenade, and everyone's frags. Of others in view that leaves out what no client shows, like banked time or a zone. Next to that it gets its trails. All else it has to remember. Never hand the full state or the trace to code that plans for a bot. `SPEC.md` section 7.1 compares what the human one knows with what a person at the client has; keep that list true when either changes.
- **Tunables are data.** Every constant in `SPEC.md` section 8 lives in one config file (`server/config/config.exs`). Never hardcode one in Rust, Elixir, or TypeScript. There are three groups:
  - `constants` of `FpsGame.Sim` are the rules of the game. They are passed into the core at match start, and stored in the demo.
  - `FpsGame.Rooms` holds the timers, the size of a room, the playback speed, the maps that a room can choose from (`maps`), and the one it starts with (`map`). The core never sees them.
  - `FpsGameWeb.Presentation` holds what only the client uses.

  Numbers that nobody tunes are Rust constants next to the code that uses them: how bots see and behave (`sim/src/bot.rs`, `sim/src/memory.rs`, `sim/src/adaptive.rs`, `sim/src/human.rs`, `sim/src/belief.rs`, `sim/src/skill.rs`, `sim/src/nav.rs`), when a grenade counts as at rest and where its blast starts (`sim/src/grenade.rs`), how contacts are solved (`sim/src/physics.rs`).
- **One wire contract.** The ABI, with the layout of every output, lives in `sim/src/abi.rs`, and the binary formats in `sim/src/plan.rs`, `sim/src/state.rs`, and `sim/src/trace.rs`; error codes are in `sim/src/error.rs`. Change them together with `server/lib/fps_game/sim.ex`, `server/assets/js/src/sim.ts`, and `server/assets/js/src/wire.ts`. "Changing the wire contract" below lists every place, and the version numbers.
- **One channel protocol.** The events of a room are documented in `server/lib/fps_game_web/channels/room_channel.ex` and `room_json.ex`, and their payloads in the types of `server/lib/fps_game/rooms.ex`. Change them together with `server/assets/js/src/room/channel.ts`.
- **The server's clock counts.** A room's phases end on its own timers. The client follows them by the durations in each `slice` message, and keeps doing so without animation frames, as in a hidden tab. A player who does not press Ready delays the others until the planning timer fires, never longer.
- **No database.** Rooms live in memory. Demos are files on disk, written and read by `FpsGame.Demos` only. Their format is that of `recording` and `record/2` there, and `just demostats` reads it too, so change them together, and raise `@version` there when you do. The `build` in a demo is the git commit of the image, which `cd.yml` passes to the `Dockerfile` as `BUILD_SHA`.

## Key Directories

```
docker/                 Development images: sim.dev.Dockerfile, server.dev.Dockerfile
sim/                    Rust crate: the simulation core (builds to wasm32-unknown-unknown)
  src/                  ABI, formats, level and capsule cast, movement, blocking, zones, combat, grenades and their physics, bots and navigation, slice resolve
  examples/             selfplay.rs, which plays bots against each other, demostats.rs, which reads demos, measure/, what both measure, and mapgen/, which writes office02.json
  tests/                Movement, burst, blocking, combat, trail, grenade, bot, preview, property, golden demo, and WASM import tests; helpers in common/
server/                 Mix project (Phoenix)
  lib/fps_game/         Domain contexts: sim (Wasmex wrapper), rooms, demos, selfcheck
  lib/fps_game_web/     Endpoint, router, controllers, channels, components
  assets/js/            TypeScript client, npm project: src/ and test/
    src/game/           What every mode shares: session, planning, playback, input, view, HUD
    src/room/           Multiplayer: channel, driver, lobby, room HUD
    src/sandbox/        Single-player sandbox: driver, dummies, tuning
  config/               config.exs, dev.exs, test.exs, prod.exs, runtime.exs
  priv/sim_fixtures/    Test config (not the game's config) and golden demos, shared by every test suite
  priv/static/maps/     Level data files: arena01, campus01, office01, and office02
  priv/static/sim/      Built .wasm module (gitignored)
  rel/                  Release scripts
  test/                 Mirrors lib/; shared helpers in test/support/
playwright/             End-to-end browser tests, npm project
scripts/                deploy.sh, run by `just deploy`
.github/workflows/      cd.yml (build and deploy the image), rollback.yml
```

## Development Commands

Every command goes through `just`, which runs it in Docker. The host runs only `git`, `just`, and `docker`; never run `cargo`, `mix`, `node`, or `npm` on it. Put new commands in the root `justfile`.

Never launch a browser or any other downloaded or freshly built binary on the host. The Mac runs Santa with an allow-list, which kills them. Browser tests run only inside Docker, through `just e2e`. Tell every subagent this too.

```sh
mise install            # install just
just install            # build the dev images, fetch dependencies, build the WASM module
just start              # run the Phoenix server on http://localhost:4000
just start-lan          # the same, open to the local network
just build              # rebuild the dev images, after a change under docker/
just sim-build          # build the WASM module, copy it to server/priv/static/sim
just sim-test           # simulation tests with coverage
just sim-bless          # rewrite the golden demos
just mapgen             # write the maps that are generated, and print their plans
just selfplay           # bots against each other, with the game's constants
just demostats demos    # how people and bots play in the demos of a directory, and how alike
just server-test        # server tests with coverage
just client-test        # TypeScript client tests
just e2e                # Playwright against the production image
just e2e room.spec --project=webkit   # with arguments for `playwright test`
just test server/test/fps_game/sim_test.exs:42   # one server test file or one test
just test-all           # sim-test, server-test, client-test, e2e
just check              # every static check below; not for playwright/
just shell server       # shell in a dev container (sim or server)
```

`just deploy <sha>` is the exception: it is for the GitHub Actions runner and uses `curl` and `jq` there. To deploy or roll back by hand, run the CD or Rollback workflow instead.

For a one-off command, use the same containers: `docker compose run --rm server mix format`, `docker compose run --rm sim cargo fmt`.

`just check` runs these, all of which must pass before work is finished:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
mix format --check-formatted
mix compile --warnings-as-errors --all-warnings
mix xref graph --format cycles --label compile-connected --fail-above 0
mix credo
mix dialyzer
npm run check           # biome check, tsc --noEmit
```

It does not cover `playwright/`. Those files are type-checked by `npx tsc` at the start of `just e2e`, and nothing lints or formats them: keep to the style of `server/assets/js/biome.json` by hand.

Both the server and the client read the built WASM file. `just start` and the test suites rebuild it first; `just test` does not, so run `just sim-build` before it after a change under `sim/`. The server compiles the file once, when it starts: restart a running one after `just sim-build`.

Image builds that fail with `UnknownIssuer` or another certificate error mean TLS inspection (Cloudflare Gateway/WARP) is active: OrbStack does not pass its CA into builds. Turn the inspection off for the build; do not disable certificate checks in a Dockerfile.

## How Work Is Done Here

The owner plays a build, says what to change, and plays again. What he has asked for, and how:

- **A round is a branch.** Build on a branch, run `just check` and `just test-all`, merge to `main` with a fast-forward only if both pass, push, and delete the branch. `main` is the only branch that stays. A push that changes only Markdown does not deploy.
- **A deploy ends every match in progress.** Do not push while he plays. After a push, wait for the CD run (`gh run watch`) and check the live site: `curl -s https://mvp-fps.richardson.co.nz/api/selfcheck | jq .abi_version`, and `/api/sandbox` for the constants.
- **Regular tests always, play tests on request.** The four suites run before every merge. `just selfplay` runs only when he asks for it: he is not sure that it measures the right thing. Bots are no measure of fun, and grenades are meant to make somebody move, not to kill, so do not judge them by kills.
- **A rule change has three parts,** which have been given to three agents at a time: the core (with `just sim-bless`, and the layouts written down for the others), the server, and the client. The client's agent runs `just e2e` last, when the other two are final, as the suites share the built WASM file and the containers.
- **Nothing but `git`, `just`, `docker`, `gh`, and `curl` runs on the Mac.** Besides the rule on browsers above: do not use a tool that starts an interpreter of the host, such as an `eval` tool with Homebrew's `python3`. Santa most likely blocked that one with a dialog, which the owner does not want to see again. Commit with plain `git`. Tell every subagent.
- **The Mac sleeps.** A long run fails when it does. `caffeinate -ims -t 3500 &` keeps it awake for the run; end it afterwards. When a browser test fails, look at the load of the host (`uptime`) before the game, and run that spec again.
- **Tests that count on live values** are loosened when a rule change asks for it, never the rule. Say which in the report.
- **Demos of the owner's matches** are in `demos/`, which git ignores. He downloads them from `/demos` (any user name; the password is `DEMOS_PASSWORD` in Coolify only) into `~/Downloads` and names the file. A demo replays only on the commit that recorded it, which it names as `build`: measure it with `just demostats` before the next deploy of a rule change, or check that commit out.
- **Reports to him** are short and plain: what is live, what was and was not verified, then what to watch for when playing.

Where the design stands, what was tried and dropped, and what is open, is in `SPEC.md` section 12.1.

## Code Conventions & Common Patterns

The reference guides are `~/Sites/code/CLAUDE.md`, `~/Sites/code/.claude/rules/elixir.md`, and `~/Sites/code/super_api/CLAUDE.md`. The points below are the ones that apply here.

### Elixir: module design

- A context is `<context>.ex` plus a `<context>/` directory. `<context>.ex` holds only the functions called from outside the context. Internal submodules are `@moduledoc false`.
- Other code calls a context through its top-level module only. Contexts reference each other as a DAG, never in both directions. A context's own submodules call each other directly, never the top-level module.
- Prefer deep modules. Avoid pass-through functions and one public function per internal step. Extend an existing function with an `opts` keyword list before adding a sibling.
- No compile-time xref cycles anywhere. No runtime cycles within a context.
- No `alias Foo.Bar, as: Baz`.
- Do not destructure in function heads; destructure in the body. Callbacks are the exception where the clause is chosen by the message, as in `handle_call/3` and `handle_info/2`, and so is the topic in `join/3`.

### Elixir: results and errors

- `fetch/1` returns `{:ok, value}` or `{:error, :not_found}`. `get/1` (value or `nil`) is rarely the right choice.
- A `case` over the app's own tagged tuples is exhaustive, with no catch-all clause. Messages arriving across a process boundary are the exception: give `handle_info/2` and `handle_cast/2` a catch-all that logs a warning.
- Compile and test with `--warnings-as-errors`.

### Elixir: processes and state

- One GenServer per room, started under a `DynamicSupervisor` and looked up through a `Registry` by room id. The room process owns phase timers, plans, and world state. It makes the seed at match start, hands it to the core, and keeps it only for the demo: the generator's state is part of the world state. When a match ends or its room closes, it writes the demo before it tells the players.
- Domain supervisors are small `use Supervisor` modules, `@moduledoc false`, `start_link(opts)` named `__MODULE__`, `strategy: :one_for_one`. Start them from the application supervisor.
- Keep game logic out of the room process. It sequences phases and calls the sim; rules live in Rust.

### Elixir: configuration and dependency injection

- Config keys are `config :fps_game, Module, key: value`. Every key has a default in `server/config/config.exs`; environments override it. Secrets and environment variables are read in `server/config/runtime.exs` only.
- Read config with `Application.fetch_env!`-style access: no defaults at the call site, no `||`. Those in `application.ex` and `runtime.exs` are the Phoenix generator's. Read it at the top of the call stack and pass values down. Prefer function arguments to config.
- Swappable dependencies are behaviours. The behaviour module is the config key, with `impl:` naming the implementation; `config.exs` sets the real one and `test.exs` sets the Mox mock. None exists yet; add Mox with the first one.

### Elixir: running the simulation

- `FpsGame.Sim` is the only caller of Wasmex. States, plans, and traces are opaque binaries outside it.
- An instance handles one call at a time; give each process that needs one its own.
- Release an instance with `FpsGame.Sim.close/1`. It is linked to the process that opened it, but outlives that process when it exits normally.

### Elixir: types and docs

- `@spec` and `@type` on public functions, with guards on public heads. Name primitives in specs with aliases such as `@type room_id :: String.t()`.
- `@moduledoc` and `@doc` describe the external API only and never restate implementation.
- Comments explain context that is not obvious from the code. Nothing else.
- Styler runs under `mix format` and owns code layout. Credo runs with `strict: true`.

### Rust (simulation core)

- No I/O, no clocks, no threads, no host imports beyond memory. Inputs in, outputs out.
- No `HashMap` or `HashSet` in simulation paths; use ordered containers or sorted indices.
- Fixed timestep only. Never scale by a variable delta.
- Every transcendental function goes through `libm` (`libm::sinf`, `libm::cosf`, `libm::sqrtf`), never `f32::sin` and the like.
- Use Rapier for collision, character movement, ray casts, and the rigid bodies of grenades. Keep `enhanced-determinism` on, and never enable `parallel`, `simd8`, or `profiler`.
- Rapier's character controller moves the players, but its capsule shape casts go through `sim/src/cast.rs`. Parry's own `f32` cast misses the 40 m floor at the 0.02 m gap the controller keeps. Do not switch back to the default query dispatcher.
- `sim/src/physics.rs` steps a grenade in a new Rapier world every tick. Never keep one from tick to tick: Rapier remembers contacts, impulses, and sleep, which the encoded state does not hold, so grenades would move differently after a slice boundary and `sim_grenade_path` would be wrong.
- The collision capsule is the configured player size shrunk on every side by the 0.02 m skin (`SKIN` in `sim/src/config.rs`), so that resting positions match the configured dimensions.
- Players block each other in `sim/src/blocking.rs`. Other players are obstacles of the full configured size, like the level.
- `sim/src/resolve.rs` fixes the order of steps within a tick. A rule must not depend on the player index where `SPEC.md` calls things simultaneous; where an index has to break a tie, say so in the code and in `SPEC.md` section 13.
- Every random draw of a rule goes through `sim/src/rng.rs`, whose state is part of the world state. Two things draw: spawning on a map with sides (`sim/src/spawning.rs`), and every shot, twice, also one that cannot miss (`combat::deviate`). Only the speed of the target makes a shot miss, on purpose. Bots draw from generators of their own.
- A change that alters the results of the golden scenarios requires `just sim-bless`; call it out in the commit. It also invalidates recorded demos: resolved again, they give other hashes. That is why each names the git commit of its build. `README.md` tells how to play an old one again.

### Rust: physically simulated things

The owner intends the whole world to be physically simulated in time, bullet drop and the like included. It is not needed for play testing. Today only grenades are rigid bodies: bullets fly straight at constant speed and move by ray cast (`sim/src/combat.rs`), and players move by the character controller. Anything that becomes physical keeps the rules that grenades follow in `sim/src/physics.rs` and `sim/src/grenade.rs`:

- **A tick is a pure function of the encoded state,** given the config, the level, and the plans. Whatever the next tick needs is in `sim/src/state.rs`: for a grenade its position, velocity, spin, fuse, whether it is at rest, and the slices until its owner has the next one. A body that is not a ball needs its orientation there as well.
- **No solver state survives a tick.** `physics::step` builds a new `PhysicsWorld`, and nothing but the ball leaves it. Being at rest is therefore a flag of ours with a threshold of ours, never Rapier's sleep.
- **Previews use the code of resolve.** The path shown while planning (`grenade::path`), what bots expect of a blast (`grenade::blast_of`), and the real flight (`grenade::advance`) all go through the same `fly`. Never write a shorter formula for a preview.
- **The order is fixed.** `Level::within` hands over the level's colliders in the order of the map.
- **Tests hold it to this.** In `sim/tests/grenades.rs`, `a_tick_depends_on_nothing_but_the_encoded_state` and `the_path_is_what_resolving_does`.

What that costs:

- Each tick of each moving grenade builds a world, copies the colliders within reach of that tick into it, and finds all contacts anew. The cost grows with the number of moving bodies and with how fast they are, as speed widens the reach. A grenade at rest costs nothing.
- A preview pays for every tick it looks ahead: the path of a throw is up to `grenade_fuse_ticks` worlds, and a bot that throws tries up to 32 throws for one plan.
- Every contact is new in every tick, so nothing is carried over that would settle a body. That is why contacts are stiff, a hook stops slow balls from bouncing, and there is one solver iteration, which is exact for a single body only. Bodies that touch each other need one world together, and these settings checked again.
- Bullet drop also concerns the aim: `combat::shoot` leads its target along a straight line.

### Changing the wire contract

There are two version numbers:

- `ABI_VERSION` in `sim/src/abi.rs`, now 19. Raise it by one when an exported function, its parameters or output, a number that crosses the boundary (error codes, bot styles), or the encoding of a plan, state, or trace changes. `/selfcheck` compares the browser's with the server's.
- `VERSION` in `sim/src/state.rs`, now 12, the first two bytes of every state. Raise it when the encoding of the state changes, together with `ABI_VERSION`. The core refuses a state of another version. Every hash changes with it, so bless the golden demos.

The memory of the bots has a version of its own in `sim/src/memory.rs`, now 9. Raise it when its layout changes, or that of what an adaptive bot adds to it in `sim/src/adaptive.rs`, or a human one in `sim/src/human.rs`. That of a human bot grows with the map and the players: 25 kB for six on the campus. The core treats a memory of another version as empty, and no host knows the layout.

Neither of the two has to change for new constants or for rules that give other results. Tests that pin them: `sim_test.exs`, `selfcheck_test.exs`, and `selfcheck_controller_test.exs` under `server/test/`, and `server/assets/js/test/sim.test.ts`.

The layouts are repeated in these places:

| Place | What it repeats |
| --- | --- |
| `sim/src/plan.rs`, `state.rs`, `trace.rs`, `abi.rs`, `error.rs` | The originals |
| `sim/tests/common/mod.rs` | A second encoder and decoder of plans, and a trace decoder |
| `server/lib/fps_game/sim.ex` | Outputs of the functions that the server calls, the empty plan, error codes |
| `server/assets/js/src/sim.ts` | Outputs of the functions that the client calls, error codes |
| `server/assets/js/src/wire.ts` | Plan, state, and trace |
| `server/test/fps_game/sim_test.exs` | Exported functions, sizes, plans, traces |
| `server/test/fps_game/rooms_test.exs`, `server/test/fps_game_web/channels/room_channel_test.exs` | Small plans, and the seed in the state |

The numbers of the bot styles are in `sim/src/bot.rs` (`Style` and `Style::ALL`), the comment on `sim_bot_plan` in `sim/src/abi.rs`, and `server/lib/fps_game/sim.ex` (`@bot_styles` and the type), which goes by position in the list. The names are also in `server/assets/js/src/sim.ts` (`BOT_STYLES`, in the order of the lobby), `room_channel.ex`, `rooms_test.exs`, `SPEC.md` section 7.1, and `README.md`.

### Checklists

A new constant of the game:

1. `sim/src/config.rs`: the field, its check in `Config::parse`, and its key in the tests there.
2. `constants` in `server/config/config.exs`, with a comment.
3. `server/priv/sim_fixtures/config.json`. The core refuses a config with a missing or an unknown key, so all three have to change together.
4. The table in `SPEC.md` section 8. `just selfplay` reads the constants out of `config.exs` line by line, so keep each on a line of its own.
5. `SIM_SECTIONS` in `server/assets/js/src/sandbox/tuning.ts`. A key that matches no pattern shows up under "Other".
6. `server/assets/js/src/game/settings.ts`, if the client needs the value.
7. `just sim-bless`, if the fixture's value changes the golden scenarios.

A new map:

1. `server/priv/static/maps/<name>.json`, in the format of `sim/src/map.rs`: `name`, `spawns`, `boxes`, `ramps`, and as options a `side` for every spawn, `zones`, and a `kind` for boxes and ramps, which only the client reads. A new kind also needs a look in `server/assets/js/src/game/level.ts`. It needs a spawn for each of `max_players`, on each side for half of them, and walls all around, as nothing happens to a player who falls out. `office02` is generated: change `sim/examples/mapgen/office02.rs`, never the file, and run `just mapgen`. `sim/src/office02.rs` tests what the map promises.
2. For bots, floors and ramps that can be walked on: `sim/src/nav.rs` builds a grid with a layer for each, linked where a player can walk from one to the next, and keeps only what can be reached on foot from a spawn. Bots do not jump, and do not walk off ledges to get somewhere, but for the human one: `Nav` also looks for places where a leap leads across or down, and `every_leap_gets_a_bot_across` in `bot.rs` tries all of them on every map.
3. A constant, `MAPS`, and `map` in `sim/tests/common/mod.rs`. The tests of the bots and `just selfplay` go through `MAPS`.
4. No spawn in sight of another, if rooms play it. On a map with sides that counts most between the sides, but as long as there are no teams, also within one. Add the map to the list in `nobody_spawns_in_sight_of_another_spawn` in `sim/tests/bots.rs`.
5. To offer it in rooms, the key `maps` of `FpsGame.Rooms`; `map` is the one that a new room starts with. The tests of `rooms.ex` and of the channel name the maps on offer. The room tests in `playwright/tests/room.spec.ts` walk by the places of `office01`, and some server tests name it. The sandbox's map is in `server/lib/fps_game_web/controllers/sandbox_controller.ex`.
6. `SPEC.md` section 7.

A change to an existing map can alter the golden scenarios and break tests that rely on its places.

A new golden scenario:

1. `scenarios()` in `sim/tests/common/mod.rs`, and the length in its type. Append it, so that the others stay as they are.
2. `just sim-bless`.
3. The list in `server/test/fps_game/selfcheck_test.exs` and the count in `playwright/tests/selfcheck.spec.ts`. On a map that no scenario used before, also the lists of maps in `sim_test.exs` and `selfcheck_controller_test.exs`.

A new control:

1. `server/assets/js/src/game/input.ts`: `CONTROL_KEYS` and `Controls` (in `planning.ts`) for a key that is held, `actions` or `commands` for one that is pressed. What it does belongs in `session.ts`.
2. The key legend, which H shows and hides, in `server/lib/fps_game_web/components/game_components.ex`, or the `help` slot of the page if only that page has it.
3. The table in `SPEC.md` section 3 and the one in `README.md`.

If it adds something to a plan, the wire contract changes too.

### Balance

Balance is explored with scripted bots before a person plays. Their planner is `sim/src/bot.rs`, `sim/src/memory.rs` is what they remember, and `sim/src/nav.rs` finds their way. `sim/src/adaptive.rs` is the style that picks tactics and learns within a match. `sim/src/human.rs` is the one that plays like a person: `sim/src/belief.rs` is where it takes the others to be, and `sim/src/skill.rs` holds its limits, with three presets. `Sim::bot_plan_with` plans with one of them; rooms and `sim_bot_plan` use the average.

`just selfplay` (`sim/examples/selfplay.rs`) plays them against each other: every pair of styles in duels, and matches of 2 to 6 players. It prints the frags, the hit rates by distance and movement, how kills come about, how grenades and bursts are used, and how often a bot sees nobody as its slice begins. Then come the habits of each style, and where on the map bots kill and die. It takes the constants of the game from `server/config/config.exs`, not those of the test fixture, and arguments change them for one run:

```sh
just selfplay map=campus01 matches=4 slices=80 burst_factor=1.25
```

The same arguments always print the same numbers, except for the times. The seed of a match decides at which spawn points its players begin, as bots play from the same places much the same way every time. What has been found so far is in `SPEC.md` section 12. `skill=novice` or `skill=expert` changes how well the bots of the style `human` play.

Bots are no measure of how people play, but `just demostats` (`sim/examples/demostats.rs`) measures how far they are from it. It plays demos again, checks every hash, and prints for each map what `selfplay` prints of the fights, and the habits of the people next to those of each style of bot. Paths are those of the repository, and must be inside it, as the container sees nothing else:

```sh
just demostats demos                       # every .json file of the directory
just demostats demos map=office01 predict=human,adaptive skill=expert
just selfplay matches=2 demos=demos/try    # writes demos of bots, to try it with
just demostats demos/try people=human      # takes the bots of a style for people
```

- **Distance.** For each habit the largest gap between the two cumulative distributions (Kolmogorov-Smirnov): 0 for the same, 1 for nothing in common, and for a share of yes and no the difference of the shares. For places it is the largest of the three axes. The overall number is the plain mean of the measures for which every style shown has 20 samples. The column "among people" compares one half of the people with the other. A bot that is no farther from people than that cannot be told apart by these numbers.
- **Prediction.** With `predict=`, a bot of the style plans every slice of every person from what the person saw, with a memory of its own that is carried along. The score is the mean of up to four parts, from 0 to 1: where the plan ends (0 at a slice's walk apart), whether it stands or walks, the direction of the zone's anchor (0 at 45 degrees apart), and the throw, which counts only if one of the two plans has one. `(empty plan)` is what doing nothing scores.
- **Left out.** Slices of a person in a run of three or more empty plans, as rooms play those for somebody who has gone. Demos that do not give their hashes any more: a change of the rules or of a map outdates them, so compare before such a change, or check out the commit they were recorded with. `demostats` names it, from the `build` of the demo. Demos of version 1 do not say it.

Demos do not record the skill of a bot. With `demos=`, matches begin like those of rooms, with player `i` at spawn `i`, because a demo cannot say otherwise, so the numbers differ from those without it. Both tools measure through `sim/examples/measure/`, and `sim/tests/measure.rs` tests it. A new habit goes into `Habit` in `habits.rs` there.

### TypeScript (client)

- `strict: true`, `noEmit: true`, bundled by esbuild through Mix aliases. Imported CSS ends up in `app.css`, next to `app.js`.
- Biome formats and lints: 2-space indent, line width 80, double quotes. Suppress a rule inline with `biome-ignore`; do not relax `biome.json`.
- The client holds no game rules. Preview comes from the WASM module; playback comes from the server trace.

### Dependencies

- Pin exactly: `==` for Wasmex, Credo, Dialyxir, Styler, and StreamData, `=` in `sim/Cargo.toml`, exact versions in `package.json`, tag and digest for Docker images, the full commit SHA with a version comment for GitHub Actions, a committed lockfile for each ecosystem. Phoenix, its libraries, and the `esbuild` package have ranges in `server/mix.exs` and are pinned by `server/mix.lock`; the version of the esbuild binary is in `server/config/config.exs`.
- No `curl ... | sh` installers.

## Important Files

| File | Purpose |
| --- | --- |
| `SPEC.md` | Game rules, controls, constants, scope, build order, open risks |
| `justfile` | Every development command |
| `mise.toml` | Pinned `just` version |
| `docker/sim.dev.Dockerfile`, `docker/server.dev.Dockerfile` | Pinned toolchains for development |
| `docker-compose.yml` | Development containers |
| `docker-compose.e2e.yml` | Production image, once with long and once with short room timers, plus Playwright, for `just e2e` |
| `Dockerfile` | Production image, built by GitHub Actions and run by Coolify |
| `.github/workflows/cd.yml` | Builds the image, pushes it to GHCR, and deploys it on every push to `main` that changes more than Markdown |
| `.github/workflows/rollback.yml` | Puts the image of an earlier commit live again |
| `scripts/deploy.sh` | Makes Coolify run the image of one commit and waits until it is live |
| `README.md` | Quick start, how to play, deploy setup, server upkeep, and rollback |
| `server/config/config.exs` | Defaults for all config keys, including the game constants |
| `server/config/runtime.exs` | Environment-derived values (port, host, secret key base, room timers, demo directory and password, build) |
| `server/lib/fps_game/application.ex` | Supervision tree |
| `server/lib/fps_game/sim.ex` | Elixir wrapper around the WASM module, with what the server needs of it |
| `server/lib/fps_game/rooms.ex` | API of the rooms, and the types of their messages |
| `server/lib/fps_game/rooms/room.ex` | The process of one room: phases, timers, resolve |
| `server/lib/fps_game/demos.ex` | Recordings of matches: their format, and writing, listing, and finding them |
| `server/lib/fps_game_web/channels/room_channel.ex`, `room_json.ex` | Channel protocol of a room, and how its payloads are encoded |
| `server/lib/fps_game_web/presentation.ex` | Constants that only the client uses |
| `server/lib/fps_game_web/components/game_components.ex` | HUD and key legend of every page with a game |
| `sim/src/lib.rs` | Rust API of the simulation core |
| `sim/src/abi.rs`, `sim/src/error.rs` | WASM entry points of the simulation core, and its error codes |
| `sim/src/config.rs` | The constants the core takes, and their limits |
| `sim/src/plan.rs`, `sim/src/state.rs`, `sim/src/trace.rs` | Binary formats |
| `sim/src/spawning.rs` | Where players begin and respawn, by side or not |
| `sim/src/resolve.rs` | Order of steps in a tick, slice resolve, and the ghost walk |
| `sim/src/trail.rs` | What a player is shown of where the others went |
| `sim/src/cast.rs` | Shape cast of the players' capsules |
| `sim/src/grenade.rs`, `sim/src/physics.rs` | Throw and blast of grenades, and how they fly, bounce, and roll |
| `sim/src/bot.rs`, `sim/src/memory.rs`, `sim/src/adaptive.rs`, `sim/src/nav.rs` | What bots see and plan, what they remember, the adaptive style with its tactics and what it learns, and how bots find their way |
| `sim/src/human.rs`, `sim/src/belief.rs`, `sim/src/skill.rs` | The style that plays like a person: its goals and the habits it learns, where it believes the others to be, and its limits |
| `sim/examples/selfplay.rs` | Bots against each other, for balance: `just selfplay` |
| `sim/examples/demostats.rs` | People and bots in recorded matches: `just demostats` |
| `sim/examples/measure/` | What the two measure, the distance and the prediction score, and reading and writing demos |
| `sim/tests/common/mod.rs` | Helpers of the Rust tests, and the golden scenarios |
| `server/assets/js/src/app.ts` | Client entry point |
| `server/assets/js/src/sim.ts` | Browser wrapper around the WASM module |
| `server/assets/js/src/wire.ts` | Browser encoding of plans and decoding of states and traces |
| `server/assets/js/src/game/session.ts` | Planning and playback of one user, without DOM, rendering, or resolving |
| `server/assets/js/src/game/input.ts` | Keys and mouse |
| `server/assets/js/src/room/driver.ts` | The client's side of a match: follows the server, sends plans |
| `server/assets/js/src/room/channel.ts` | The client's side of the channel protocol |
| `playwright/tests/players.ts` | Fixtures for tests with several players |
| `server/priv/sim_fixtures/config.json` | Constants for tests and golden demos, apart from the game's |
| `server/priv/sim_fixtures/golden.json` | Golden demos; written only by `just sim-bless` |
| `server/priv/static/maps/office02.json` | The headquarters for two sides, which a new room starts with; written only by `just mapgen` |
| `sim/examples/mapgen/office02.rs` | The headquarters as code |
| `server/priv/static/maps/office01.json` | The office of one floor, for rooms |
| `server/priv/static/maps/campus01.json` | The campus with a building of two floors, the other map for rooms |
| `server/priv/static/maps/arena01.json` | The arena, for the sandbox and most tests |
| `server/priv/static/robots.txt` | Must disallow everything; rooms are found by link only |

## Runtime/Tooling Preferences

- **Versions via pinned images.** Rust, Elixir, Erlang, and Node versions are pinned by tag and digest in the Dockerfiles. `mise.toml` pins only `just`. The root `Dockerfile` and `docker/` repeat the Rust, Elixir, and Node pins; change them together. The Playwright image in `docker-compose.e2e.yml` must match `@playwright/test` in `playwright/package.json`.
- **JavaScript:** npm with `package-lock.json`. Not Bun, not Yarn, not pnpm.
- **Biome and TypeScript:** npm devDependencies, run through `npm run check` (part of `just check`).
- **Bundling:** esbuild through Mix aliases (`assets.build`, `assets.deploy`). No Vite or webpack.
- **WASM host on the server:** Wasmex. No Rustler NIF for the simulation; a native build can drift from the browser's WASM build.
- **Rust target:** `wasm32-unknown-unknown`.
- **Deploy:** every push to `main` goes live, unless it changes only Markdown files. GitHub Actions builds the root `Dockerfile`, pushes the image to GHCR, and tells Coolify to run it. The server builds nothing. Every deploy ends the matches in progress. Settings are in `README.md`.
- **Where it runs:** https://mvp-fps.richardson.co.nz, on the server `personal` of the Coolify team "Samuel Richardson". The team "Vodon" is unrelated; never touch it.
- **What the workflows need:** the Actions secret `COOLIFY_TOKEN` and the variables `COOLIFY_APP_UUID` and `DEPLOY_HOST`. The image name `ghcr.io/rodeoclash/mvp_game_test` is written in both `.github/workflows/cd.yml` and `scripts/deploy.sh`, and the script talks only to Coolify Cloud (`app.coolify.io`).
- **Server upkeep** is set up on the server, not in this repository: security updates and a timer that reboots when an update asks for it. A rebuilt server needs the timer again; see `README.md`.
- **CI builds and deploys the image only.** It runs no tests or checks, and there are no git hooks. Run them locally through `just` before every commit; follow the testing rule below.

## Testing & QA

After any change, run the suite for the area touched (`just sim-test`, `just server-test`, `just client-test`, `just e2e`). Before every commit run `just check` and `just test-all`. A change under `sim/` requires all four suites.

| Suite | Frameworks | Line coverage required |
| --- | --- | --- |
| `just sim-test` | `cargo test`, `proptest` | 90% |
| `just server-test` | ExUnit, `stream_data` | 85% |
| `just client-test` | Vitest | none |
| `just e2e` | Playwright in Chromium, Firefox, and WebKit, against the production image | none |

Firefox runs with a window, under `xvfb-run`, because it has no WebGL when headless without a GPU. It draws nothing in a window that is covered, so its tests run one at a time, and `playwright/tests/players.ts` gives each player of a room test a browser and an X server of their own.

Room tests use the `matchOf` and `lobbyOf` fixtures from `players.ts`. Their server never ends planning by itself in practice; `test.use({ isQuick: true })` picks the one with short timers, for tests about those.

Rules:

- Server test files mirror `server/lib/` and end in `_test.exs`. Shared helpers, case templates, and stubs live in `server/test/support/`.
- Default to `async: true`. A test that changes application env must be `async: false` and restore the value in `on_exit`.
- Define mocks once in `server/test/test_helper.exs` with `Mox.defmock(Mock, for: Behaviour)`. Never change `impl:` config inside a test; use `Mox.stub_with/2` or `expect/3`.
- A test waits for every process it set to work before it ends.
- Inject failures through function arguments or behaviour mocks, never by breaking the environment.
- Do not hardcode values that must be unique (room ids, player ids); generate them.
- Use `Phoenix.ChannelTest` for channel behaviour, through `server/test/support/channel_case.ex`.

The test config is not the game's config. `server/priv/sim_fixtures/config.json` has the same keys as `constants` in `server/config/config.exs` and its own values: today `move_speed` is 7 instead of 10.5, `bullet_speed` 60 instead of 400, and `bullet_damage` 25 instead of 40.

- The fixture is what the Rust tests, Vitest, `/selfcheck`, and every replay of the golden demos use. The other server tests, the sandbox, and rooms use `config.exs`, and so does the rest of `just e2e`.
- Tuning `config.exs` leaves the golden hashes alone. Green golden tests say nothing about the live values.
- Tuning can break server and end-to-end tests that count on live values, such as the number of hits that kill.
- Changing the fixture needs `just sim-bless`, and breaks Rust and Vitest expectations derived from it. Do not change it only to follow the game.

Determinism is the property most worth testing here:

- **Golden demos.** `server/priv/sim_fixtures/golden.json` holds seeds, plans, and per-slice state hashes. Each scenario names its `map` and must be replayed on it; `GET /api/selfcheck` gives the browser the path of each in `map_paths`. All four suites replay it: native Rust, Wasmex, Node, and each browser through the `/selfcheck` page. Every hash must match. Scenarios are defined in `sim/tests/common/mod.rs`.
- **No host imports.** `sim/tests/wasm_artifact.rs` fails if the built module imports anything.
- **Preview equals resolve.** A plan produced by the ghost walk, resolved alone on the server, ends at the previewed position. A grenade follows the path that `sim_grenade_path` gave for the plan so far, whatever the plan does after the throw.
- **Bots.** Their plans are always valid, on every map. What neither its view nor its trails show a bot changes neither its plan nor its memory. `sim/tests/trails.rs` tests that, and what trails show. The golden scenario `bots` has one bot of each of the five plain styles, in the order of the style numbers. `adaptive` has two adaptive bots, a camper, and a rusher. `human` has two human bots, a camper, and an adaptive one. In all three, each memory is passed on from slice to slice, and each bot gets the trace of the slice before. The server's tests compute their plans again.
- **Plan validation.** Property tests that plans with more frames than a slice has ticks, or with a turn over the cap, are rejected. So is anything done after placing a zone. Examples test that a zone placed or dropped after the last tick of the slice is, that a frame that only turns or throws takes a tick, that a plan has at most one throw, and that turns in a burst are valid only with banked time.
- **Trace filtering**, once it exists. An enemy never in line of sight never appears in a player's trace.
