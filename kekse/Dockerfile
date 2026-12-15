# syntax=docker/dockerfile:1

FROM golang:1.26-alpine AS builder

WORKDIR /src

COPY go.mod go.sum ./
RUN go mod download

COPY . .
RUN CGO_ENABLED=0 GOOS=linux go build -trimpath -ldflags="-s -w" -o /out/kekse-bot ./cmd/bot

FROM alpine:3.21

RUN apk add --no-cache ca-certificates tzdata && \
    addgroup -S app && \
    adduser -S -G app app && \
    mkdir -p /data && \
    chown -R app:app /data

WORKDIR /app
COPY --from=builder /out/kekse-bot /app/kekse-bot

ENV DB_PATH=/data/kekse.db

USER app
VOLUME ["/data"]

ENTRYPOINT ["/app/kekse-bot"]
