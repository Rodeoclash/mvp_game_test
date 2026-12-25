# Repository Guidelines

> **State of the repo:** it contains `SPEC.md` and this file. No code exists yet. Everything below that names a path, command, or module is the agreed target, taken from `SPEC.md` and from the conventions of the reference project at `~/Sites/code/super_api`. Create things to match; update this file when reality differs.

## Project Overview

A browser prototype of a simultaneous-turn first-person shooter. Players plan a 1 s "slice" of game time, all plans resolve at once, and characters fire automatically at enemies entering a player-placed overwatch zone. The prototype exists to find out whether the mechanics can be tuned into something fun before a rebuild in a real engine.

`SPEC.md` is the source of truth for rules, controls, constants, scope, and build order. Read it before any gameplay work. Section 10 lists what is out of scope; do not build those things. Section 11 gives the build order (single-player sandbox first).

## Architecture & Data Flow

Three parts, one authority:

| Part | Tech | Role |
| --- | --- | --- |
| Simulation core | Rust, compiled to one WASM module | All game rules: movement, zones, bullets, damage, respawn. Pure and deterministic |
| Server | Elixir, Phoenix Channels, Wasmex | Rooms, phase timers, plan validation, authoritative resolve, per-player trace filtering, demo recording |
| Client | TypeScript, Three.js, the same WASM module | Rendering, input, ghost-walk preview, trace playback, demo viewer |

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
  S-->>C: trace filtered to what this player could see
  Note over C: Action: play trace at PLAYBACK_SPEED
  S->>S: append slice (plans + hash) to demo
```

Architectural rules that must hold:

- **One binary.** The server and the browser load the same `.wasm` file. Never reimplement a game rule in Elixir or TypeScript; add it to the Rust core and call it.
- **Determinism.** The core takes no wall-clock time and no host randomness. Fixed timestep (`TICK_RATE`). All randomness comes from one generator seeded per match. Trigonometry comes from a pure-Rust library compiled into the module, not from the host. Iterate collections in a defined order.
- **Server authority.** Clients send plans and nothing else. The server validates each plan (budget, turn rate) before resolving. No client ever receives another player's plan, and traces include an enemy only for ticks where it was in line of sight.
- **Plans, not positions.** A plan is one input frame per tick (move direction, view delta, jump, wait) plus the zone. A demo is config + map id + seed + every plan + a state hash per slice; replaying it must reproduce every hash.
- **Tunables are data.** Every constant in `SPEC.md` section 8 lives in one config file, is passed into the core at match start, and is stored in the demo. Never hardcode one in Rust, Elixir, or TypeScript.
- **No database.** Rooms live in memory. Demos are files on disk.

## Key Directories

Planned layout:

```
sim/                    Rust crate: the simulation core (builds to wasm32-unknown-unknown)
server/                 Mix project (Phoenix)
  lib/fps_game/         Domain contexts: rooms, sim (Wasmex wrapper), demos, maps
  lib/fps_game_web/     Endpoint, router, channels, controllers
  assets/js/            TypeScript client (Three.js), npm project
  config/               config.exs, dev.exs, test.exs, runtime.exs
  priv/maps/            Level data files
  priv/static/          Built client assets and the .wasm module
  test/                 Mirrors lib/; shared helpers in test/support/
demos/                  Recorded matches (gitignored)
```

## Development Commands

Task runner is `just`; put recipes in a root `justfile`. Target recipes:

```sh
mise install            # install pinned toolchains
just install            # mix deps.get, npm install, build the wasm module
just start              # run the Phoenix server
just sim-build          # cargo build --release --target wasm32-unknown-unknown, copy to server/priv/static
just test server/test/fps_game/rooms_test.exs:42   # one file or one test
just test-all           # mix test, cargo test, client tests
just check              # every static check below
```

Static checks, all of which must pass before work is finished:

```sh
mix format --check-formatted
mix compile --warnings-as-errors --all-warnings
mix xref graph --format cycles --label compile-connected --fail-above 0
mix credo
mix dialyzer
cargo fmt --check && cargo clippy -- -D warnings
biome check
tsc --noEmit
```

Rebuild the WASM module after any change under `sim/`; both the server and the client read the built file.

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

- Config keys are `config :fps_game, Module, key: value`. Every key has a default in `config/config.exs`; environments override it. Secrets and environment variables are read in `config/runtime.exs` only.
- Read config with `Application.fetch_env!`-style access: no defaults at the call site, no `||`. Read it at the top of the call stack and pass values down. Prefer function arguments to config.
- Swappable dependencies are behaviours. The behaviour module is the config key, with `impl:` naming the implementation; `config.exs` sets the real one and `test.exs` sets the Mox mock.

### Elixir: types and docs

- `@spec` and `@type` on public functions, with guards on public heads. Name primitives in specs (`room_id :: Ecto.UUID.t()`-style aliases).
- `@moduledoc` and `@doc` describe the external API only and never restate implementation.
- Comments explain context that is not obvious from the code. Nothing else.
- Styler runs under `mix format` and owns code layout. Credo runs with `strict: true`.

### Rust (simulation core)

- No I/O, no clocks, no threads, no host imports beyond memory. Inputs in, outputs out.
- No `HashMap` iteration in simulation paths; use ordered containers or sorted indices.
- Fixed timestep only. Never scale by a variable delta.
- Any change that alters simulation results invalidates existing demos. Bump a sim version stored in the demo and say so in the change description.

### TypeScript (client)

- `strict: true`, `noEmit: true`, bundled by esbuild through Mix aliases.
- Biome formats and lints: 2-space indent, line width 80, double quotes. Suppress a rule inline with `biome-ignore`; do not relax `biome.json`.
- The client holds no game rules. Preview comes from the WASM module; playback comes from the server trace.

### Dependencies

- Pin exactly: `==` for Mix tooling deps, exact versions in `package.json`, a committed lockfile for each ecosystem.
- No `curl ... | sh` installers.

## Important Files

| File | Purpose |
| --- | --- |
| `SPEC.md` | Game rules, controls, constants, scope, build order, open risks |
| `mise.toml` | Pinned toolchain versions |
| `justfile` | Every development command |
| `server/config/config.exs` | Defaults for all config keys, including the game constants |
| `server/config/runtime.exs` | Environment-derived values (demo-list secret, port, demo directory) |
| `server/lib/fps_game/application.ex` | Supervision tree |
| `sim/src/lib.rs` | WASM entry points of the simulation core |
| `server/assets/js/app.ts` | Client entry point |
| `server/priv/static/robots.txt` | Must disallow everything; rooms are found by link only |

## Runtime/Tooling Preferences

- **Versions via mise.** Match the reference project: Elixir `1.20.5-otp-29`, Erlang `29.2`. Pin Rust and Node in the same `mise.toml`.
- **JavaScript:** npm with `package-lock.json`. Not Bun, not Yarn, not pnpm.
- **Biome:** run the `biome` binary installed by mise. Never `npx biome`.
- **Bundling:** esbuild through Mix aliases (`assets.build`, `assets.deploy`). No Vite or webpack.
- **WASM host on the server:** Wasmex. No Rustler NIF for the simulation; a native build can drift from the browser's WASM build.
- **Rust target:** `wasm32-unknown-unknown`.
- **Git hooks:** lefthook, mirroring the reference repo (format, compile with warnings as errors, Credo, xref cycles, Biome). Do not commit with `--no-verify`.

## Testing & QA

Frameworks: ExUnit with Mox and `stream_data` on the server, `cargo test` for the core, Playwright for end-to-end browser tests if they are added.

```sh
mix test --warnings-as-errors                 # server suite
mix test test/fps_game/rooms_test.exs:42      # one test
mix test --cover                              # coverage
cargo test                                    # simulation core
```

Rules:

- Test files mirror `lib/` and end in `_test.exs`. Shared helpers, case templates, and stubs live in `test/support/`.
- Default to `async: true`. A test that changes application env must be `async: false` and restore the value in `on_exit`.
- Define mocks once in `test/test_helper.exs` with `Mox.defmock(Mock, for: Behaviour)`. Never change `impl:` config inside a test; use `Mox.stub_with/2` or `expect/3`.
- A test waits for every process it set to work before it ends.
- Inject failures through function arguments or behaviour mocks, never by breaking the environment.
- Do not hardcode values that must be unique (room ids, player ids); generate them.
- Use `Phoenix.ChannelTest` for channel behaviour. The reference project has no channel tests to copy from.

Determinism is the property most worth testing here:

- **Golden demos.** Keep a few recorded demos in the test fixtures. Replaying each must reproduce every stored per-slice state hash. Run this in `cargo test` and through Wasmex in `mix test`.
- **Preview equals resolve.** A plan produced by the ghost walk, resolved alone on the server, ends at the previewed position.
- **Plan validation.** Property tests that plans exceeding the time budget or the turn-rate cap are rejected.
- **Trace filtering.** An enemy never in line of sight never appears in a player's trace.

No coverage threshold is set yet. The reference project enforces one in `mix.exs` (`test_coverage: [summary: [threshold: ...]]`); add one once the server suite exists.
