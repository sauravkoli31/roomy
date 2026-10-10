# Build environment for the Debian package. Used by scripts/build-deb.sh.
FROM rust:1.89-bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config \
    && rm -rf /var/lib/apt/lists/*

RUN cargo install cargo-deb --version 3.6.4 --locked \
    && rm -rf /usr/local/cargo/registry

# clippy lets the same image lint the Linux build.
RUN rustup component add clippy

WORKDIR /src
