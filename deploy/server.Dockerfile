FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY web/ web/
RUN CARGO_NET_RETRY=5 cargo build --release --locked -p raydesk-server && mkdir /data

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build --chown=65532:65532 /data /data
COPY --from=build /src/target/release/raydesk-server /raydesk-server
ENV RAYDESK_LISTEN=0.0.0.0:9120 RAYDESK_DB=/data/raydesk.db
EXPOSE 9120 3478/tcp 3478/udp
ENTRYPOINT ["/raydesk-server"]
