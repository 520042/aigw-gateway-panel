# Multi-stage build for the single-node gateway.
# Build:  docker build -f deploy/Dockerfile -t gateway-next .
# Run:    docker run -p 8830:8830 -e GATEWAY_ADMIN_TOKEN=... -v gateway-data:/data gateway-next
#
# Stage 1 builds the web console with Node (the rust image has no npm);
# stage 2 compiles the workspace with the bundle already in place so
# rust-embed embeds exactly this artifact.
FROM node:22 AS web-build
WORKDIR /web
COPY web-src ./
RUN npm ci && npm run typecheck && npm run test && npm run build
# vite outputs to /web/../web-dist; move it somewhere stable for the next stage.
RUN mkdir /artifacts && cp -r /web-dist/. /artifacts/

FROM rust:1.88 AS rust-build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web-build /artifacts web-dist
RUN cargo build --release --locked --workspace

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates sqlite3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rust-build /build/target/release/gatewayd /usr/local/bin/gatewayd
COPY --from=rust-build /build/target/release/gateway-provider-host /usr/local/bin/gateway-provider-host
ENV GATEWAY_DATA_DIR=/data \
    GATEWAY_KEY_FILE=/data/secrets/master.key
VOLUME ["/data"]
EXPOSE 8830
# The key file lives INSIDE the data volume so first start can create it and
# every credential stays with the database it decrypts.
ENTRYPOINT ["/usr/local/bin/gatewayd"]
CMD ["--host", "0.0.0.0", "--port", "8830"]
