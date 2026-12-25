# renovate: datasource=docker depName=rust
ARG RUST_VERSION=1.100.1-slim-trixie@sha256:ad7ede69a91f2774ba938f9beeb7971568f056854f269b7be7b27cfb4d72062e

FROM rust:${RUST_VERSION}

# renovate: datasource=crate depName=cargo-llvm-cov
ARG CARGO_LLVM_COV_VERSION=0.9.4

RUN rustup target add wasm32-unknown-unknown && \
    rustup component add rustfmt clippy llvm-tools-preview

RUN cargo install cargo-llvm-cov --version "${CARGO_LLVM_COV_VERSION}" --locked
