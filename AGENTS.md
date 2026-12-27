# Repository Guidelines

> **State of the repo:** the simulation core (movement, blocking, the world-anchored overwatch zone, bullets, grenades, damage, respawn, the plans of bots), its Elixir and browser wrappers, a self-check page, a single-player sandbox (`/sandbox`), multiplayer rooms (`/r/<uuid>`: lobby, bots, networked slice loop, scoreboard, reconnect), two maps (rooms play `office01`; the sandbox plays `arena01`), the test suites, and the production image exist. The other zone variants, trace filtering, the player model, and match demos do not: for now every client receives the full state and trace. Text below about those parts is the agreed target, taken from `SPEC.md`. Update this file when reality differs.

## Project Overview

A browser prototype of a simultaneous-turn first-person shooter. Players plan a 1 s "slice" of game time, all plans resolve at once, and characters fire automatically at enemies entering a player-placed overwatch zone. The prototype exists to find out whether the mechanics can be tuned into something fun before a rebuild in a real engine.

`SPEC.md` is the source of truth for rules, controls, constants, scope, and build order. Read it before any gameplay work. Section 10 lists what is out of scope; do not build those things. Section 11 gives the build order (single-player sandbox first).

## Architecture & Data Flow

Three parts, one authority:

| Part | Tech | Role |
| --- | --- | --- |
| Simulation core | Rust with Rapier, compiled to one WASM module | All game rules: movement, zones, bullets, grenades, damage, respawn. Also plans for bots. Pure and deterministic |
| Server | Elixir, Phoenix Channels, Wasmex | Rooms, phase timers, plan validation, authoritative resolve, per-player trace filtering, demo recording |
| Client | TypeScript, Three.js, the same WASM module | Rendering, input, ghost-walk preview, trace playback, demo viewer |

The target flow of one slice:

```mermaid
sequenceDiagram
  participant C as Client (TS + WASM)
  participant S as Room process (Elixir)
  participant W as Sim (WASM via Wasmex)
  Note over C: Planning: ghost walk runs locally in WASM
  C->>S: plan draft (on every change), then Ready
  Note over S: all Ready or PLANNING_SECONDS elapsed
  S->>W: config, map, seed, world state, all plans
  W-->>S: new world state, per-tick trace, state hash
  S-->>C: trace filtered to what this player could see (target; unfiltered today)
  Note over C: Action: play trace at PLAYBACK_SPEED
  S->>S: append slice (plans + hash) to demo (target)
```

Architectural rules that must hold:

- **One binary.** The server and the browser load the same `.wasm` file. Never reimplement a game rule in Elixir or TypeScript; add it to the Rust core and call it.
- **Determinism.** The core takes no wall-clock time and no host randomness. Fixed timestep (`TICK_RATE`). All randomness comes from one generator seeded per match. Trigonometry comes from `libm`, compiled into the module, not from the host. Iterate collections in a defined order.
- **Server authority.** Clients send plans and nothing else. The server validates each plan (budget, turn rate) before resolving. No client ever receives another player's plan. Traces are to include an enemy only for ticks where it was in line of sight; that filter belongs in `payload_for/2` in `server/lib/fps_game/rooms/room.ex`, which today returns everything. Room messages go to each player separately, never over PubSub, and the client looks players up by slot and tolerates missing ones, so that the filter can be added.
- **Plans, not positions.** A plan is one input frame per tick (move direction, view delta, jump, wait) plus the zone or the throw of a grenade. A demo is config + map id + seed + every plan + a state hash per slice; replaying it must reproduce every hash.
- **Bots are the core's.** The core computes a bot's plan from the state its slice starts from and the bot's style (`FpsGame.Sim.bot_plan/4`). The room only passes it on, and keeps nothing about a bot but its style and name. The same state, player, and style always give the same plan.
- **Tunables are data.** Every constant in `SPEC.md` section 8 lives in one config file (`server/config/config.exs`), is passed into the core at match start, and is stored in the demo. Never hardcode one in Rust, Elixir, or TypeScript.
- **One wire contract.** The ABI, with the layout of every output, lives in `sim/src/abi.rs`, and the binary formats in `sim/src/plan.rs`, `sim/src/state.rs`, and `sim/src/trace.rs`; error codes are in `sim/src/error.rs`. Change them together with `server/lib/fps_game/sim.ex`, `server/assets/js/src/sim.ts`, and `server/assets/js/src/wire.ts`.
- **One channel protocol.** The events of a room are documented in `server/lib/fps_game_web/channels/room_channel.ex` and `room_json.ex`, and their payloads in the types of `server/lib/fps_game/rooms.ex`. Change them together with `server/assets/js/src/room/channel.ts`.
- **The server's clock counts.** A room's phases end on its own timers. The client follows them by the durations in each `slice` message, and keeps doing so without animation frames, as in a hidden tab. A player who does not press Ready delays the others until the planning timer fires, never longer.
- **No database.** Rooms live in memory. Demos are files on disk.

## Key Directories

```
docker/                 Development images: sim.dev.Dockerfile, server.dev.Dockerfile
sim/                    Rust crate: the simulation core (builds to wasm32-unknown-unknown)
  src/                  ABI, formats, movement, zones, combat, grenades and their physics, bots, slice resolve
  tests/                Movement, combat, grenade, bot, preview, property, golden demo, and WASM import tests
server/                 Mix project (Phoenix)
  lib/fps_game/         Domain contexts: sim (Wasmex wrapper), rooms, selfcheck
  lib/fps_game_web/     Endpoint, router, controllers, channels, components
  assets/js/            TypeScript client, npm project: src/ and test/
    src/game/           What every mode shares: session, planning, playback, input, view, HUD
    src/room/           Multiplayer: channel, driver, lobby, room HUD
    src/sandbox/        Single-player sandbox: driver, dummies, tuning
  config/               config.exs, dev.exs, test.exs, prod.exs, runtime.exs
  priv/sim_fixtures/    Test config and golden demos, shared by every test suite
  priv/static/maps/     Level data files: arena01 and office01
  priv/static/sim/      Built .wasm module (gitignored)
  rel/                  Release scripts
  test/                 Mirrors lib/; shared helpers in test/support/
playwright/             End-to-end browser tests, npm project
scripts/                deploy.sh, run by `just deploy`
.github/workflows/      cd.yml (build and deploy the image), rollback.yml
```

## Development Commands

Every command goes through `just`, which runs it in Docker. The host runs only `git`, `just`, and `docker`; never run `cargo`, `mix`, `node`, or `npm` on it. Put new commands in the root `justfile`.

```sh
mise install            # install just
just install            # build the dev images, fetch dependencies, build the WASM module
just start              # run the Phoenix server on http://localhost:4000
just start-lan          # the same, open to the local network
just build              # rebuild the dev images, after a change under docker/
just sim-build          # build the WASM module, copy it to server/priv/static/sim
just sim-test           # simulation tests with coverage
just sim-bless          # rewrite the golden demos
just server-test        # server tests with coverage
just client-test        # TypeScript client tests
just e2e                # Playwright against the production image
just e2e room.spec --project=webkit   # with arguments for `playwright test`
just test server/test/fps_game/sim_test.exs:42   # one server test file or one test
just test-all           # sim-test, server-test, client-test, e2e
just check              # every static check below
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

Both the server and the client read the built WASM file. `just start` and the test suites rebuild it first; `just test` does not, so run `just sim-build` before it after a change under `sim/`. The server compiles the file once, when it starts: restart a running one after `just sim-build`.

Image builds that fail with `UnknownIssuer` or another certificate error mean TLS inspection (Cloudflare Gateway/WARP) is active: OrbStack does not pass its CA into builds. Turn the inspection off for the build; do not disable certificate checks in a Dockerfile.

## Code Conventions & Common Patterns

The reference guides are `~/Sites/code/CLAUDE.md`, `~/Sites/code/.claude/rules/elixir.md`, and `~/Sites/code/super_api/CLAUDE.md`. The points below are the ones that apply here.

### Elixir: module design

- A context is `<context>.ex` plus a `<context>/` directory. `<context>.ex` holds only the functions called from outside the context. Internal submodules are `@moduledoc false`.
- Other code calls a context through its top-level module only. Contexts reference each other as a DAG, never in both directions. A context's own submodules call each other directly, never the top-level module.
- Prefer deep modules. Avoid pass-through functions and one public function per internal step. Extend an existing function with an `opts` keyword list before adding a sibling.
- No compile-time xref cycles anywhere. No runtime cycles within a context.
- No `alias Foo.Bar, as: Baz`.
- Do not destructure in function heads; destructure in the body.

### Elixir: results and errors

- `fetch/1` returns `{:ok, value}` or `{:error, :not_found}`. `get/1` (value or `nil`) is rarely the right choice.
- A `case` over the app's own tagged tuples is exhaustive, with no catch-all clause. Messages arriving across a process boundary are the exception: give `handle_info/2` and `handle_cast/2` a catch-all that logs a warning.
- Compile and test with `--warnings-as-errors`.

### Elixir: processes and state

- One GenServer per room, started under a `DynamicSupervisor` and looked up through a `Registry` by room id. The room process owns phase timers, plans, the seed, and world state.
- Domain supervisors are small `use Supervisor` modules, `@moduledoc false`, `start_link(opts)` named `__MODULE__`, `strategy: :one_for_one`. Start them from the application supervisor.
- Keep game logic out of the room process. It sequences phases and calls the sim; rules live in Rust.

### Elixir: configuration and dependency injection

- Config keys are `config :fps_game, Module, key: value`. Every key has a default in `server/config/config.exs`; environments override it. Secrets and environment variables are read in `server/config/runtime.exs` only.
- Read config with `Application.fetch_env!`-style access: no defaults at the call site, no `||`. Read it at the top of the call stack and pass values down. Prefer function arguments to config.
- Swappable dependencies are behaviours. The behaviour module is the config key, with `impl:` naming the implementation; `config.exs` sets the real one and `test.exs` sets the Mox mock. None exists yet; add Mox with the first one.

### Elixir: running the simulation

- `FpsGame.Sim` is the only caller of Wasmex. States, plans, and traces are opaque binaries outside it.
- An instance handles one call at a time; give each process that needs one its own.
- Release an instance with `FpsGame.Sim.close/1`. It is linked to the process that opened it, but outlives that process when it exits normally.

### Elixir: types and docs

- `@spec` and `@type` on public functions, with guards on public heads. Name primitives in specs (`room_id :: Ecto.UUID.t()`-style aliases).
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
- Every random draw goes through `sim/src/rng.rs`, whose state is part of the world state. A shot always draws twice, whatever its spread.
- A change that alters simulation results requires `just sim-bless`; call it out in the commit. It also invalidates recorded demos, so once those exist, bump a sim version stored in the demo.

### TypeScript (client)

- `strict: true`, `noEmit: true`, bundled by esbuild through Mix aliases. Imported CSS ends up in `app.css`, next to `app.js`.
- Biome formats and lints: 2-space indent, line width 80, double quotes. Suppress a rule inline with `biome-ignore`; do not relax `biome.json`.
- The client holds no game rules. Preview comes from the WASM module; playback comes from the server trace.

### Dependencies

- Pin exactly: `==` for Wasmex and Mix tooling deps, `=` in `sim/Cargo.toml`, exact versions in `package.json`, tag and digest for Docker images, the full commit SHA with a version comment for GitHub Actions, a committed lockfile for each ecosystem.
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
| `scripts/deploy.sh` | Makes Coolify run the image of one commit and waits until it is live |
| `README.md` | Quick start, deploy setup, and rollback |
| `server/config/config.exs` | Defaults for all config keys, including the game constants |
| `server/config/runtime.exs` | Environment-derived values (port, host, secret key base, room timers) |
| `server/lib/fps_game/application.ex` | Supervision tree |
| `server/lib/fps_game/sim.ex` | Elixir wrapper around the WASM module |
| `server/lib/fps_game/rooms.ex` | API of the rooms, and the types of their messages |
| `server/lib/fps_game/rooms/room.ex` | The process of one room: phases, timers, resolve |
| `server/lib/fps_game_web/channels/room_channel.ex` | Channel protocol of a room |
| `sim/src/lib.rs` | Rust API of the simulation core |
| `sim/src/abi.rs` | WASM entry points of the simulation core |
| `sim/src/grenade.rs`, `sim/src/physics.rs` | Throw and blast of grenades, and how they fly, bounce, and roll |
| `sim/src/bot.rs`, `sim/src/nav.rs` | Plans of the bots, and how they find their way |
| `server/assets/js/src/app.ts` | Client entry point |
| `server/assets/js/src/sim.ts` | Browser wrapper around the WASM module |
| `server/assets/js/src/wire.ts` | Browser encoding of plans and decoding of states and traces |
| `server/assets/js/src/game/session.ts` | Planning and playback of one user, without DOM, rendering, or resolving |
| `server/assets/js/src/room/driver.ts` | The client's side of a match: follows the server, sends plans |
| `server/priv/sim_fixtures/golden.json` | Golden demos; written only by `just sim-bless` |
| `server/priv/static/maps/office01.json` | The office, which rooms play: key `map` of `FpsGame.Rooms` |
| `server/priv/static/maps/arena01.json` | The arena, for the sandbox and most tests |
| `server/priv/static/robots.txt` | Must disallow everything; rooms are found by link only |

## Runtime/Tooling Preferences

- **Versions via pinned images.** Rust, Elixir, Erlang, and Node versions are pinned by tag and digest in the Dockerfiles. `mise.toml` pins only `just`. The root `Dockerfile` and `docker/` repeat the Rust, Elixir, and Node pins; change them together. The Playwright image in `docker-compose.e2e.yml` must match `@playwright/test` in `playwright/package.json`.
- **JavaScript:** npm with `package-lock.json`. Not Bun, not Yarn, not pnpm.
- **Biome and TypeScript:** npm devDependencies, run through `npm run check` (part of `just check`).
- **Bundling:** esbuild through Mix aliases (`assets.build`, `assets.deploy`). No Vite or webpack.
- **WASM host on the server:** Wasmex. No Rustler NIF for the simulation; a native build can drift from the browser's WASM build.
- **Rust target:** `wasm32-unknown-unknown`.
- **Deploy:** every push to `main` goes live, unless it changes only Markdown files. GitHub Actions builds the root `Dockerfile`, pushes the image to GHCR, and tells Coolify to run it. The server builds nothing. Settings are in `README.md`.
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

Determinism is the property most worth testing here:

- **Golden demos.** `server/priv/sim_fixtures/golden.json` holds seeds, plans, and per-slice state hashes. Each scenario names its `map` and must be replayed on it; `GET /api/selfcheck` gives the browser the path of each in `map_paths`. All four suites replay it: native Rust, Wasmex, Node, and each browser through the `/selfcheck` page. Every hash must match. Scenarios are defined in `sim/tests/common/mod.rs`.
- **No host imports.** `sim/tests/wasm_artifact.rs` fails if the built module imports anything.
- **Preview equals resolve.** A plan produced by the ghost walk, resolved alone on the server, ends at the previewed position. A grenade follows the path that `sim_grenade_path` gave for its throw.
- **Bots.** Their plans are always valid, on every map. The golden scenario `bots` has one bot of each style, in the order of the style numbers, and the server's tests compute its plans again.
- **Plan validation.** Property tests that plans exceeding the time budget or the turn-rate cap are rejected.
- **Trace filtering**, once it exists. An enemy never in line of sight never appears in a player's trace.
