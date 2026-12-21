# 多阶段构建：编译环境仅用于产出二进制，运行镜像保持精简。
FROM rust:1-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
COPY migrations ./migrations
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /build/target/release/edu-resource-rs /app/edu-resource-rs
COPY --from=builder /build/target/release/seed_admin /app/seed_admin
COPY static ./static
COPY src/elib/templates ./elib/templates
COPY migrations ./migrations

RUN mkdir -p data/tls uploads media elib/elibrary elib/images elib/css elib/download/tools \
    && chmod +x /app/edu-resource-rs /app/seed_admin

ENV PORT=3100 \
    DATABASE_URL=/app/data/edu.db \
    MEDIA_DIR=/app/media \
    ELIB_ROOT=/app/elib \
    STATIC_DIR=/app/static \
    UPLOAD_DIR=/app/uploads \
    TLS_DIR=/app/data/tls \
    TLS_HOST=localhost \
    RUST_LOG=edu_resource_rs=info

EXPOSE 3100
VOLUME ["/app/data", "/app/media", "/app/elib", "/app/uploads"]

ENTRYPOINT ["/app/edu-resource-rs"]
