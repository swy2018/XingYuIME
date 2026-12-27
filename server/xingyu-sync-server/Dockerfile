FROM rust:1-bookworm AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY core ./core
COPY server ./server
RUN cargo build --release --locked -p xingyu-sync-server

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 xingyu \
    && useradd -u 1000 -g 1000 -m -s /usr/sbin/nologin xingyu \
    && mkdir -p /data && chown 1000:1000 /data
WORKDIR /app
COPY --from=builder /app/target/release/xingyu-sync-server /usr/local/bin/xingyu-sync-server
USER 1000:1000
ENV XINGYU_DATA_DIR=/data
ENV XINGYU_BIND=0.0.0.0:18795
VOLUME ["/data"]
EXPOSE 18795
CMD ["xingyu-sync-server"]
