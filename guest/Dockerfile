FROM rust:1.100-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /workbench
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --locked --release --bin guest-agent --bin workbench-mcp

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
COPY --from=build --chown=65534:65534 /workbench/target/release/guest-agent /usr/local/bin/guest-agent
COPY --from=build --chown=65534:65534 /workbench/target/release/workbench-mcp /usr/local/bin/workbench-mcp
USER 65534:65534
ENV WORKBENCH_GUEST_AUTOSTART=1
ENTRYPOINT ["/usr/local/bin/workbench-mcp"]
