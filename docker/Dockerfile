# Linux development image: the engine's toolchain at the repo's version.
# Keep in step with rust-toolchain.toml.
FROM rust:1.100.1-bookworm

# What the engine's build and tests need (the repository's tooling is Rust too: cargo xtask).
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        libssl-dev pkg-config file \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy rustfmt

# Not root: permission tests would pass for the wrong reason. The directories exist here so
# that the named volumes mounted on them start out owned by this user.
RUN useradd --create-home --uid 1000 --shell /bin/bash dev \
    && mkdir -p /work/target /usr/local/cargo/registry \
    && chown -R dev:dev /work /usr/local/cargo/registry \
    && git config --system --add safe.directory /work

USER dev
WORKDIR /work
