# syntax=docker/dockerfile:1
# Local speech-to-text. whisper.cpp is built once and pinned to a release.
FROM rust:1.100-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS speech
RUN apt-get update && apt-get install -y --no-install-recommends cmake git ca-certificates curl \
    && git clone --depth 1 --branch v1.8.3 https://github.com/ggml-org/whisper.cpp.git /whisper \
    && test "$(git -C /whisper rev-parse HEAD)" = "2eeeba56e9edd762b4b38467bab96c2517163158" \
    && cmake -S /whisper -B /whisper/b -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
        -DWHISPER_BUILD_TESTS=OFF -DGGML_NATIVE=OFF \
    && cmake --build /whisper/b -j "$(nproc)" --target whisper-cli \
    && curl -fsSL -o /ggml-tiny.en.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en.bin \
    && echo "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f  /ggml-tiny.en.bin" | sha256sum -c -

FROM rust:1.100-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /workbench
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY viewer ./viewer
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/workbench/target \
    cargo build --locked --release --bin guest-agent --bin workbench-mcp --bin guest-session --bin workbench-egress \
    && mkdir /out \
    && cp target/release/guest-agent target/release/workbench-mcp target/release/guest-session target/release/workbench-egress /out/

# The viewer for Windows, for a PC that has Docker but no Rust.
FROM rust:1.100-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS viewer-windows-build
RUN apt-get update && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 \
    && rustup target add x86_64-pc-windows-gnu
WORKDIR /workbench
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY viewer ./viewer
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/workbench/target \
    cargo build --locked --release --target x86_64-pc-windows-gnu --bin workbench-viewer \
    && mkdir /out && cp target/x86_64-pc-windows-gnu/release/workbench-viewer.exe /out/

FROM scratch AS viewer-windows
COPY --from=viewer-windows-build /out/ /

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS desktop
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        xvfb x11-utils x11-xkb-utils xdotool xclip wmctrl dbus dbus-x11 \
        xfwm4 xfce4-panel xfce4-whiskermenu-plugin xfdesktop4 xfce4-settings xfce4-terminal \
        thunar mousepad ristretto firefox-esr \
        greybird-gtk-theme elementary-xfce-icon-theme librsvg2-common \
        fonts-dejavu-core fonts-liberation2 fonts-noto-color-emoji libgomp1 \
        tmux bash-completion git curl ca-certificates python3 jq ripgrep nano less procps file zip unzip \
    && rm -rf /var/lib/apt/lists/* /usr/share/doc/* /usr/share/man/* \
    && groupadd --gid 10001 guest \
    && useradd --uid 10001 --gid 10001 --create-home --home-dir /home/guest --shell /bin/bash guest \
    && groupadd --gid 10002 control \
    && useradd --uid 10002 --gid 10002 --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin control \
    && groupadd --gid 10003 egress \
    && useradd --uid 10003 --gid 10003 --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin egress
COPY guest/rootfs/ /
RUN chmod 0755 /usr/local/bin/wb-* \
    && mkdir -p /home/guest/box /home/guest/.config \
    && chown -R 10001:10001 /home/guest \
    && chmod 0750 /home/guest

FROM desktop
COPY --from=build /out/ /usr/local/bin/
# Local speech-to-text, used only when the AI or the person asks for a transcript.
COPY --from=speech /whisper/b/bin/whisper-cli /usr/local/bin/whisper-cli
COPY --from=speech /ggml-tiny.en.bin /usr/local/share/workbench/ggml-tiny.en.bin
RUN chmod 0755 /usr/local/bin/whisper-cli && chmod 0644 /usr/local/share/workbench/ggml-tiny.en.bin
# The control service runs as uid 10002. Desktop programs run as uid 10001, so
# nothing started inside the guest desktop can read the control token.
USER 10002:10002
ENV DISPLAY=:99
ENTRYPOINT ["/usr/local/bin/guest-agent"]
