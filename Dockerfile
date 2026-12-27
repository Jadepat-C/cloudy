# syntax=docker/dockerfile:1
# Two images from one file: the Rust server, which also serves the built web app (the default), and the worker that
# opens people's files to make thumbnails and searchable text (--target worker).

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

# the worker needs other people's programs, so it gets an ordinary distribution and none of the server's access
FROM alpine:3.24 AS worker
RUN apk add --no-cache ffmpeg vips-tools vips-heif libde265 poppler-utils libraw-tools \
    tesseract-ocr tesseract-ocr-data-eng tesseract-ocr-data-tha
# more OCR languages: add tesseract-ocr-data-<code> packages here and set OCR_LANGUAGES
COPY --from=api /src/target/release/cloudy /usr/local/bin/cloudy
USER 65532:65532
ENV BIND_ADDR=0.0.0.0:8091 RUST_LOG=cloudy=info
EXPOSE 8091
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 CMD ["/usr/local/bin/cloudy", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/cloudy"]
CMD ["worker"]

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
