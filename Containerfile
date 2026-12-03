FROM docker.io/library/rust:1.100.1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock README.md ./
COPY wsgator ./wsgator
COPY ws-mini-server ./ws-mini-server
RUN cargo build --locked --release --package wsgator --features diagnostic-container

FROM docker.io/library/debian:bookworm-slim
COPY --from=build /src/target/release/wsgator /usr/local/bin/wsgator
USER 65532:65532
WORKDIR /work
ENV TERM=xterm-256color
ENTRYPOINT ["/usr/local/bin/wsgator"]
