# syntax=docker/dockerfile:1
# One image: the Rust server, which also serves the built web app.

FROM node:24-alpine AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

FROM rust:1-alpine AS api
# a C toolchain for the TLS library (used for email and an https document server)
RUN apk add --no-cache musl-dev gcc g++ make cmake perl linux-headers file
WORKDIR /src
# dependencies first, so that changing the source doesn't rebuild them
COPY backend/Cargo.toml backend/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs && cargo build --release && rm -rf src
COPY backend/ ./
# COPY keeps old times, which would make cargo think the placeholder build is still fresh
RUN touch src/lib.rs src/main.rs && cargo build --release
RUN file target/release/cloudy | grep -q static || { echo "cloudy is not statically linked" >&2; exit 1; }

# no shell, package manager or C library: almost nothing to patch or to use after a break-in
FROM gcr.io/distroless/static-debian13:nonroot
COPY --from=api /src/target/release/cloudy /usr/local/bin/cloudy
COPY --from=web /web/dist /srv/web
ENV BIND_ADDR=0.0.0.0:8090 \
    DATA_DIR=/data \
    STATIC_DIR=/srv/web \
    RUST_LOG=cloudy=info
EXPOSE 8090
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=3 CMD ["/usr/local/bin/cloudy", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/cloudy"]
CMD ["serve"]
