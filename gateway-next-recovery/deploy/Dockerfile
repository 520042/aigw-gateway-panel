# Multi-stage build for the single-node gateway.
# Build:  docker build -f deploy/Dockerfile -t gateway-next .
# Run:    docker run -p 8830:8830 -e GATEWAY_ADMIN_TOKEN=... -v gateway-data:/data gateway-next
FROM rust:1.88 AS rust-build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY web-src web-src
# vite outputs to /build/web-dist (outDir ../web-dist), which rust-embed reads.
RUN cd web-src && npm ci && npm run typecheck && npm run test && npm run build \
 && cargo build --release --locked --workspace

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates sqlite3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rust-build /build/target/release/gatewayd /usr/local/bin/gatewayd
ENV GATEWAY_DATA_DIR=/data \
    GATEWAY_KEY_FILE=/data/secrets/master.key
VOLUME ["/data"]
EXPOSE 8830
# The data volume must be writable by the container user; on a personal host
# the container runs as root for simplicity, or mount the volume with a
# matching UID (see deploy/DEPLOY.md).
ENTRYPOINT ["/usr/local/bin/gatewayd"]
CMD ["--host", "0.0.0.0", "--port", "8830"]
