# Stessa Debian del runtime: rust:slim segue la stable corrente e può linkare
# una glibc più recente di bookworm.
FROM rust:1-slim-bookworm AS chef
RUN cargo install cargo-chef --locked
RUN apt-get update && apt-get install -y \
    pkg-config libssl-dev cmake \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app

# Step 1: generate recipe from dependency graph (cacheable)
FROM chef AS planner
COPY Cargo.toml Cargo.lock* ./
COPY proto/ proto/
COPY src/ src/
RUN cargo chef prepare --recipe-path recipe.json

# Step 2: build only dependencies (cached until Cargo.toml/Cargo.lock change)
FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
# proto è una dipendenza per percorso: la ricetta non la contiene e cook non la troverebbe.
COPY proto/ proto/
RUN cargo chef cook --release --recipe-path recipe.json

# Step 3: build the actual binary (only recompiles app code)
COPY Cargo.toml Cargo.lock* ./
COPY src/ src/
RUN cargo build --release

# Runtime image
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y \
    ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/droplink-relay /app/target/release/lan-cert /usr/local/bin/

# Utente e volume di lan-cert: un volume nuovo eredita il proprietario di /data.
RUN useradd --system --uid 10001 --no-create-home lancert \
    && install -d -o 10001 -g 10001 -m 0700 /data

# Web templates + shared CSS — served at runtime from filesystem (not embedded).
# Modifying files here and rebuilding only invalidates this layer, not the Rust binary.
COPY web/ /app/web/
ENV WEB_ROOT=/app/web
# glibc crea fino a 8 arene per core: due bastano e riducono la frammentazione.
ENV MALLOC_ARENA_MAX=2
WORKDIR /app

EXPOSE 8080 3340 8081

ENTRYPOINT ["droplink-relay"]
CMD ["--http-addr", "0.0.0.0:8080", "--relay-port", "3340", "--domain", "share.droplnk.app"]
