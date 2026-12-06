# syntax=docker/dockerfile:1.7
#
# duned in one container — the slim image: the Rust daemon and nothing else.
#
#   docker build -f deploy/docker/Dockerfile -t dunebot:dev .
#   docker run -d -p 127.0.0.1:8788:8788 -v duned-data:/data dunebot:dev
#
# The build context is the **repository root**, because the COPY paths below are `duned/…`. The
# compose file in this directory sets that context for you.
#
# Shape, and why it is this shape
# -------------------------------
# * **Builder: `rust:1-alpine`.** Alpine's native target *is* a musl target, so `cargo build` on an
#   amd64 host produces `x86_64-unknown-linux-musl` and on an arm64 host `aarch64-unknown-linux-musl`
#   — no `rustup target add`, no cross linker, no `TARGETARCH` handed to a `--target` flag. One file
#   serves both architectures because buildx builds this stage *on* each platform; the arch is still
#   declared (`ARG TARGETARCH`) so the image labels and the build log say which one it was.
# * **Runtime: `distroless/static`.** A static musl binary needs no libc, and a distroless/static
#   image has no shell, no package manager, no Python and no Node — `ldd` on the shipped binary says
#   `not a dynamic executable`, and `command -v python3 node` finds nothing because there is no
#   `command` to run it with either. That is the whole point: the attack surface of this image is one
#   binary plus `/data`.
# * **No init and no probe script.** The binary is PID 1 and handles SIGTERM itself (see
#   `shutdown_signal` in `duned/src/main.rs`), and the HEALTHCHECK runs `duned healthcheck` — a
#   subcommand, because there is no shell here to run `wget` in.
# * **No cargo dependency-cache layer.** A stub `main.rs` + rebuild trick saves a couple of minutes on
#   a warm rebuild and risks shipping the stub when Cargo's timestamps disagree with the layer cache.
#   The measured cold build is ~4 minutes; correctness is worth more than that on an image people
#   build once.

ARG RUST_IMAGE=rust:1-alpine

# --------------------------------------------------------------------------------------------------
# Build the daemon. Static musl, stripped, on the platform buildx is building for.
# --------------------------------------------------------------------------------------------------
FROM ${RUST_IMAGE} AS build

ARG TARGETARCH

# musl-dev is what `cc` needs for the two C dependencies (`rusqlite` bundles SQLite, `ring` carries
# assembly). `file` is only so the build log states what came out — the runtime image has neither.
RUN apk add --no-cache musl-dev file

WORKDIR /src
# Two build-time facts, both measurable:
#  * `strip=symbols` + fat LTO + `opt-level=z` + one codegen unit is the difference between a 14.5 MB
#    binary and a ~9 MB one; `panic=abort` is deliberately NOT set — a panic in one task should not
#    take the process with it.
#  * `relocation-model=static` is what makes the result a *classic* static executable instead of
#    static-PIE. With the musl target's default, `ldd` says "statically linked" (a static PIE keeps
#    relocations); with this flag it says "not a dynamic executable", which is the property the image
#    is claiming.
#    It is passed to `cargo rustc`, not through RUSTFLAGS: RUSTFLAGS applies to every crate, including
#    the proc-macro dylibs built for the host, and a static relocation model cannot link a dylib.
ENV CARGO_TERM_COLOR=never \
    RUSTFLAGS="-C strip=symbols" \
    CARGO_PROFILE_RELEASE_LTO=true \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    CARGO_PROFILE_RELEASE_OPT_LEVEL=z

COPY duned/Cargo.toml duned/Cargo.lock ./
COPY duned/src ./src
COPY duned/assets ./assets
# `src/genui.rs` embeds the plugin bundle from `setup/` with `include_bytes!`, so it has to be in the
# build context at the same relative path it has in the repository.
COPY setup/plugins/dune-genui/desktop/plugin.js /setup/plugins/dune-genui/desktop/plugin.js

RUN cargo rustc --release --locked --target-dir /build --bin duned -- -C relocation-model=static \
 && install -D -m 0755 /build/release/duned /out/duned \
 && mkdir -p /out/data \
 && file /out/duned

# --------------------------------------------------------------------------------------------------
# Runtime: distroless/static, non-root, one binary, one volume.
# --------------------------------------------------------------------------------------------------
FROM gcr.io/distroless/static-debian12:nonroot

ARG TARGETARCH
ARG DUNED_VERSION=0.11.19

LABEL org.opencontainers.image.title="duned" \
      org.opencontainers.image.description="Dunebot host service: pairing, device registry, 30s WS tickets and the relay front door. Single static Rust binary, no Python, no Node." \
      org.opencontainers.image.source="https://github.com/macblizzard/dunebot" \
      org.opencontainers.image.url="https://github.com/macblizzard/dunebot" \
      org.opencontainers.image.documentation="https://github.com/macblizzard/dunebot/blob/main/deploy/docker/README.md" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${DUNED_VERSION}" \
      org.opencontainers.image.base.name="gcr.io/distroless/static-debian12:nonroot" \
      com.dunebot.arch="${TARGETARCH}"

COPY --from=build /out/duned /usr/local/bin/duned
# The state directory exists in the image so a named volume created by Docker inherits its owner:
# uid 65532 (`nonroot`) can write here without the volume ever being chowned by hand.
COPY --from=build --chown=65532:65532 /out/data /data

# DUNED_HOME is what the binary reads first; DUNE_HOME is what the systemd unit and old installs set.
# Both point at the volume so either name works. `DUNED_BIND=0.0.0.0` plus its opt-in is what a
# published port requires — the boundary is the port mapping you choose (`-p 127.0.0.1:8788:8788`
# keeps it on host loopback), because a container cannot publish a port to a loopback-only listener.
ENV DUNE_HOME=/data \
    DUNED_HOME=/data \
    HOME=/data \
    DUNED_PORT=8788 \
    DUNED_BIND=0.0.0.0 \
    DUNED_ALLOW_NON_LOOPBACK=1 \
    DUNED_BROWSER_PORT=8790

WORKDIR /data
USER 65532:65532

# The service port. 8790 (the browser/sign-in channel) is deliberately loopback-only inside the
# container and is not exposed: those routes carry no device credential.
EXPOSE 8788
VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/duned", "healthcheck"]

ENTRYPOINT ["/usr/local/bin/duned", "serve"]
