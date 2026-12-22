FROM rust:1.100-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /workbench
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --locked --release --bin guest-agent --bin workbench-mcp --bin guest-session

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        xvfb \
        fluxbox \
        xterm \
        x11-apps \
        x11-utils \
        xdotool \
        xfonts-base \
        ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --create-home --home-dir /home/guest --shell /usr/sbin/nologin guest \
    && mkdir -p /home/guest/workspace /home/guest/.browser-profile \
    && chown -R 10001:10001 /home/guest
COPY --from=build --chown=10001:10001 /workbench/target/release/guest-agent /usr/local/bin/guest-agent
COPY --from=build --chown=10001:10001 /workbench/target/release/workbench-mcp /usr/local/bin/workbench-mcp
COPY --from=build --chown=10001:10001 /workbench/target/release/guest-session /usr/local/bin/guest-session
USER 10001:10001
ENV HOME=/home/guest
ENV WORKBENCH_GUEST_AUTOSTART=1
ENV WORKBENCH_DESKTOP_MODE=synthetic
ENTRYPOINT ["/usr/local/bin/workbench-mcp"]
