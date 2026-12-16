# gittem demo "cloud node": a gm node in a Linux container.
# Build from the repo root:  docker build -f deploy/cloud-node/Dockerfile -t gittem/node .
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p gm && cp target/release/gm /gm

FROM rust:1-slim-bookworm
RUN apt-get update \
 && apt-get install -y --no-install-recommends git python3 ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /gm /usr/local/bin/gm
ENV GITTEM_CLOUD=1
ENTRYPOINT ["gm", "node"]
