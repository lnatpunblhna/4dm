# Build from the repository root with the workspace lockfile.
FROM rust:1-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY extensions/Cargo.toml extensions/
COPY native-audio/Cargo.toml native-audio/
COPY native-rtc/Cargo.toml native-rtc/
COPY native-screen/Cargo.toml native-screen/
# Cargo needs targets for workspace members and local path dependencies,
# even when building only the headless server.
RUN mkdir -p src extensions/src native-audio/src native-rtc/src native-screen/src && \
    touch src/main.rs extensions/src/lib.rs native-audio/src/lib.rs native-rtc/src/lib.rs native-screen/src/lib.rs
COPY server/Cargo.toml server/
COPY server/src server/src
RUN cargo build --release --locked -p fourdm-server

FROM debian:bookworm-slim
RUN mkdir /data && chown 10001:10001 /data
COPY --from=builder /build/target/release/4dm-server /usr/local/bin/4dm-server
USER 10001:10001
WORKDIR /data
EXPOSE 47830/tcp 8787/tcp
ENTRYPOINT ["4dm-server", "0.0.0.0:47830", "--db", "/data/4dm.sqlite3"]
