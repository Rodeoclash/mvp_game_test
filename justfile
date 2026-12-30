sim := "docker compose run --rm sim"
server := "docker compose run --rm server"
e2e_compose := "docker compose -f docker-compose.e2e.yml"

# List every recipe
[private]
default:
    @just --list

# Build the dev images
build:
    docker compose build

# Build images, fetch dependencies, build the WASM module
install: build && sim-build
    {{ server }} mix deps.get
    {{ server }} npm ci --prefix assets/js

# Run the Phoenix server on http://localhost:4000
start: sim-build
    docker compose up server

# Run the Phoenix server for every device on the local network
start-lan: sim-build
    @echo
    @echo "Anyone on this network can now reach the server, and play at"
    @echo
    @echo "    http://<address of this Mac>:4000"
    @echo
    @echo "The address is in System Settings > Network > Wi-Fi (or Ethernet) > Details > TCP/IP."
    @echo "Let Docker accept incoming connections if macOS asks. 'just start' closes the port again."
    @echo
    BIND_ADDRESS=0.0.0.0 docker compose up server

# Build the WASM module and copy it to server/priv/static/sim
sim-build:
    {{ sim }} cargo build --release --locked --target wasm32-unknown-unknown
    {{ sim }} mkdir -p ../server/priv/static/sim
    {{ sim }} cp target/wasm32-unknown-unknown/release/fps_sim.wasm ../server/priv/static/sim/sim.wasm

# Simulation tests with coverage
sim-test: sim-build
    {{ sim }} cargo llvm-cov --locked --fail-under-lines 90

# Rewrite the golden demos: maps, seeds, plans, and state hashes
sim-bless:
    docker compose run --rm -e BLESS=1 sim cargo test --locked --test golden

# Write the maps that are generated, and print a plan of each storey
mapgen:
    {{ sim }} cargo run --locked --example mapgen

# Play bots against each other with the game's constants: map=<name> matches=<n> slices=<n> skill=<name> demos=<dir> <constant>=<value>
selfplay *args:
    docker compose run --rm -w /work sim cargo run --manifest-path sim/Cargo.toml --release --locked --example selfplay -- {{ args }}

# How people and bots play in recorded matches, and how alike: <demo or dir> map=<name> predict=<styles or all> skill=<name> people=<style>
demostats *args:
    docker compose run --rm -w /work sim cargo run --manifest-path sim/Cargo.toml --release --locked --example demostats -- {{ args }}

# Server tests with coverage
server-test: sim-build
    {{ server }} mix test --cover --warnings-as-errors

# TypeScript client tests
client-test: sim-build
    {{ server }} npm test --prefix assets/js

# Run one server test file, or one test with file:line
test file:
    {{ server }} mix test {{ quote(trim_start_match(file, "server/")) }}

# Playwright against the production image, with any arguments for `playwright test`
e2e *args:
    PLAYWRIGHT_ARGS={{ quote(args) }} {{ e2e_compose }} up --build --abort-on-container-exit --exit-code-from playwright; \
    status=$?; \
    {{ e2e_compose }} down -v; \
    exit $status

# Every test suite
test-all: sim-test server-test client-test e2e

# Every static check
check:
    {{ sim }} cargo fmt --check
    {{ sim }} cargo clippy --locked --all-targets -- -D warnings
    {{ server }} mix format --check-formatted
    {{ server }} mix compile --warnings-as-errors --all-warnings
    {{ server }} mix xref graph --format cycles --label compile-connected --fail-above 0
    {{ server }} mix credo
    {{ server }} mix dialyzer
    {{ server }} npm run check --prefix assets/js

# Put the image of a commit live through Coolify; GitHub Actions runs this, see README.md
deploy sha:
    scripts/deploy.sh {{ quote(sha) }}

# Open a shell in a service container (sim or server)
shell service:
    docker compose run --rm {{ service }} bash
