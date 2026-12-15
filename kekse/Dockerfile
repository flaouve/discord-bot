# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS builder

WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim

RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates tzdata && \
    rm -rf /var/lib/apt/lists/* && \
    groupadd --system app && \
    useradd --system --gid app --home-dir /app --no-create-home app && \
    mkdir -p /app /data && \
    chown -R app:app /app /data

WORKDIR /app
COPY --from=builder /src/target/release/kekse-bot /app/kekse-bot

ENV DB_PATH=/data/kekse.db

USER app
VOLUME ["/data"]

ENTRYPOINT ["/app/kekse-bot"]
