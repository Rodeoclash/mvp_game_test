# renovate: datasource=docker depName=rust
ARG RUST_VERSION=1.100.1-slim-trixie@sha256:ad7ede69a91f2774ba938f9beeb7971568f056854f269b7be7b27cfb4d72062e
# renovate: datasource=docker depName=node
ARG NODE_VERSION=26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e
# renovate: datasource=docker depName=hexpm/elixir
ARG ELIXIR_VERSION=1.20.5-erlang-29.2-debian-trixie-20261123@sha256:46ab8c100ae19b27d71a327b5d7e3727674ca7d6e337604cc5a913805d5cee17
# renovate: datasource=docker depName=debian
ARG DEBIAN_VERSION=trixie-20261123-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

FROM rust:${RUST_VERSION} AS sim

WORKDIR /build

RUN rustup target add wasm32-unknown-unknown

COPY sim/Cargo.toml sim/Cargo.lock ./
COPY sim/src src
RUN cargo build --release --locked --target wasm32-unknown-unknown

FROM node:${NODE_VERSION} AS node_modules

WORKDIR /build

COPY server/assets/js/package.json server/assets/js/package-lock.json ./
RUN npm ci --omit=dev

FROM hexpm/elixir:${ELIXIR_VERSION} AS build

ENV MIX_ENV=prod

WORKDIR /app

RUN apt-get update && \
    apt-get install -yq --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*

RUN mix local.hex --force && \
    mix local.rebar --force

COPY server/mix.exs server/mix.lock ./
RUN mix deps.get --only prod

# Only compile-time config, so a change to runtime.exs does not recompile the dependencies.
COPY server/config/config.exs server/config/prod.exs config/
RUN mix deps.compile
RUN mix assets.setup

COPY server/priv priv
COPY server/lib lib
COPY server/assets assets
COPY --from=node_modules /build/node_modules assets/js/node_modules
COPY --from=sim /build/target/wasm32-unknown-unknown/release/fps_sim.wasm priv/static/sim/sim.wasm
RUN mix assets.deploy
RUN mix compile

COPY server/config/runtime.exs config/
COPY server/rel rel
RUN mix release

FROM debian:${DEBIAN_VERSION}

RUN apt-get update && \
    apt-get install -yq --no-install-recommends \
    ca-certificates \
    curl \
    libncurses6 \
    libstdc++6 \
    locales \
    openssl && \
    rm -rf /var/lib/apt/lists/* && \
    sed -i '/en_US.UTF-8/s/^# //g' /etc/locale.gen && \
    locale-gen

ENV LANG=en_US.UTF-8 \
    PORT=4000 \
    DEMO_DIR=/app/demos

WORKDIR /app

# The release writes its evaluated runtime config under /app at boot.
# A new volume on /app/demos takes over the owner of that directory.
RUN mkdir demos && chown nobody /app demos
COPY --from=build --chown=nobody:root /app/_build/prod/rel/fps_game ./

# The full git commit, which the recorded matches name. Late, so that it leaves the layers above cached.
ARG BUILD_SHA=dev
ENV BUILD_SHA=${BUILD_SHA}

USER nobody

EXPOSE 4000

HEALTHCHECK CMD curl --fail http://localhost:4000/health/live || exit 1

CMD ["/app/bin/server"]
