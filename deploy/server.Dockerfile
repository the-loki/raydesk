FROM rust:1-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19 AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY locales/ locales/
COPY web/ web/
RUN CARGO_NET_RETRY=5 cargo build --release --locked -p raydesk-server && mkdir /data

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=build --chown=65532:65532 /data /data
COPY --from=build /src/target/release/raydesk-server /raydesk-server
ENV RAYDESK_LISTEN=0.0.0.0:9120 RAYDESK_DB=/data/raydesk.db
EXPOSE 9120 3478/tcp 3478/udp
ENTRYPOINT ["/raydesk-server"]
