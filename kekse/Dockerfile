# syntax=docker/dockerfile:1

FROM rust:1-alpine AS builder

RUN apk add --no-cache \
    build-base \
    ca-certificates

WORKDIR /src

# Cache dependency compilation separately from application sources
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && \
    echo "pub fn _dummy() {}" > src/lib.rs && \
    echo "fn main() {}" > src/main.rs && \
    TARGET="$(rustc -vV | sed -n 's/host: //p')" && \
    RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked --target "$TARGET" && \
    rm -rf src "target/${TARGET}/release/kekse"* "target/${TARGET}/release/deps/kekse"* "target/${TARGET}/release/deps/libkekse"*

# Build the real static musl binary
COPY src ./src
RUN touch src/lib.rs src/main.rs && \
    TARGET="$(rustc -vV | sed -n 's/host: //p')" && \
    rm -rf "target/${TARGET}/release/.fingerprint/kekse"* && \
    RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked --target "$TARGET" && \
    cp "target/${TARGET}/release/kekse-bot" /kekse-bot && \
    strip /kekse-bot && \
    mkdir -p /data && \
    chown 65532:65532 /data

FROM scratch

# CA certificates for rustls TLS connections (Discord API/Gateway & reqwest)
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt

# Writable SQLite data directory owned by non-root user (65532:65532)
COPY --from=builder --chown=65532:65532 /data /data

# Statically linked release binary (fonts are embedded via include_bytes!)
COPY --from=builder /kekse-bot /kekse-bot

ENV DB_PATH=/data/kekse.db \
    SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt

USER 65532:65532
VOLUME ["/data"]

ENTRYPOINT ["/kekse-bot"]
