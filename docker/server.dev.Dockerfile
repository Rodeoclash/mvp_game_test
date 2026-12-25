# renovate: datasource=docker depName=node
ARG NODE_VERSION=26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e
# renovate: datasource=docker depName=hexpm/elixir
ARG ELIXIR_VERSION=1.20.5-erlang-29.2-debian-trixie-20261123@sha256:46ab8c100ae19b27d71a327b5d7e3727674ca7d6e337604cc5a913805d5cee17

FROM node:${NODE_VERSION} AS node

FROM hexpm/elixir:${ELIXIR_VERSION}

ENV MIX_HOME=/opt/mix \
    HEX_HOME=/opt/hex

RUN apt-get update && \
    apt-get install -yq --no-install-recommends \
    build-essential \
    ca-certificates \
    curl \
    git \
    inotify-tools && \
    rm -rf /var/lib/apt/lists/*

COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm && \
    ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx

RUN mix local.hex --force && \
    mix local.rebar --force

EXPOSE 4000
