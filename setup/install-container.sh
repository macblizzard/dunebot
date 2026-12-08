#!/bin/sh
# Dunebot host installer — one command, one container.
#
#   curl -fsSL https://dunebot.app/install | sh
#
# What it does, in order:
#
#   1. finds Docker (and installs it from the distro's own repository when it is missing and this
#      script is allowed to `sudo`);
#   2. pulls the image (ghcr.io/macblizzard/dunebot:latest, or the tag in DUNE_TAG);
#   3. starts one container named `dunebot`, with its state on a named volume, so an upgrade is this
#      same command again;
#   4. waits for `/v1/health` to answer and prints the URL to open, plus the first-run steps.
#
# It binds to loopback by default. Publishing on a network interface is an explicit opt-in because
# the service uses plaintext HTTP; a private deployment should put HTTPS or Tailscale Serve in front.
# DUNE_BIND and DUNE_PORT change the address and port.
#
# Requirements, stated before the 1.1 GB pull and checked where this script can check them: Docker
# with Linux containers, 2 GB of memory for Docker (4 GB when more than one bot will run), about 3 GB
# free on the Docker data root, and port 8788 free. A machine below these warns and continues where
# the consequence would still be correct (a low-memory box can still serve); a missing daemon, a
# non-Linux runtime or an unsupported architecture stops here.
#
# Re-running is an upgrade. `--uninstall` removes the container and keeps state; `--uninstall --purge`
# removes the volume as well.
#
# Environment:
#   DUNE_TAG=full-0.34        the image tag (default: latest)
#   DUNE_PORT=8788            the published port on the host
#   DUNE_BIND=0.0.0.0         publish on every interface (plaintext HTTP; explicit opt-in)
#   DUNE_NAME=dunebot         the container name
#   DUNE_VOLUME=dunebot-data  the volume that holds every bot, session and credential
#   DUNE_NO_INSTALL=1         never touch the package manager; fail if Docker is missing
#   DUNED_ALLOW_PRIVATE_BARK=1 accept a Bark relay on a private or LAN address (off by default: the
#                             relay refuses loopback, LAN and tailnet destinations unless this is set)
#   DUNED_AUTH_REQUESTS_PER_MINUTE=300  the daemon's per-principal /v1 request budget (30-3600)
#
# `--with-agent-desktop` adds a second container: the accessibility sidecar (`desktopd`) that lets a
# bot drive **native** applications by element instead of by pixel. The bot computer itself — an X
# screen, x11vnc, Chromium on CDP — is already in the main image; this is only for AT-SPI, and it is
# why it is a flag and not the default: 1.3 GB, musl vs glibc, one more container.
set -eu

IMAGE=${DUNE_IMAGE:-ghcr.io/macblizzard/dunebot}
TAG=${DUNE_TAG:-latest}
NAME=${DUNE_NAME:-dunebot}
VOLUME=${DUNE_VOLUME:-dunebot-data}
PORT=${DUNE_PORT:-8788}
BIND=${DUNE_BIND:-127.0.0.1}
HEALTH_TIMEOUT=${DUNE_HEALTH_TIMEOUT:-120}
# The optional accessibility sidecar. `AGENT_DESKTOP=1` is set by `--with-agent-desktop`.
AGENT_DESKTOP=${DUNE_AGENT_DESKTOP:-0}
DESKTOP_IMAGE=${DUNE_DESKTOP_IMAGE:-ghcr.io/macblizzard/dunebot-desktop}
DESKTOP_TAG=${DUNE_DESKTOP_TAG:-1.4.0}
DESKTOP_NAME=${DUNE_DESKTOP_NAME:-$NAME-desktop}
NETWORK=${DUNE_NETWORK:-$NAME-net}

say() { printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

need_root() {
    if [ "$(id -u)" -eq 0 ]; then SUDO=""
    elif command -v sudo >/dev/null 2>&1; then SUDO="sudo"
    else SUDO=""; fi
}

have_docker() { command -v docker >/dev/null 2>&1; }

install_docker() {
    [ "${DUNE_NO_INSTALL:-0}" = "1" ] && die "Docker is not installed and DUNE_NO_INSTALL=1"
    [ -n "$SUDO" ] || [ "$(id -u)" -eq 0 ] || die "Docker is not installed and there is no sudo to install it"
    say "Docker is not installed — installing it from this system's own repository."
    if command -v apt-get >/dev/null 2>&1; then
        $SUDO apt-get update -qq
        $SUDO apt-get install -y -qq docker.io >/dev/null
    elif command -v dnf >/dev/null 2>&1; then
        $SUDO dnf install -y -q docker >/dev/null
    elif command -v yum >/dev/null 2>&1; then
        $SUDO yum install -y -q docker >/dev/null
    elif command -v apk >/dev/null 2>&1; then
        $SUDO apk add --no-cache docker >/dev/null
    elif command -v pacman >/dev/null 2>&1; then
        $SUDO pacman -Sy --noconfirm docker >/dev/null
    else
        die "no known package manager to install Docker with; install Docker and run this again"
    fi
    if command -v systemctl >/dev/null 2>&1; then
        $SUDO systemctl enable --now docker >/dev/null 2>&1 || $SUDO systemctl start docker >/dev/null 2>&1 || true
    elif command -v rc-update >/dev/null 2>&1; then
        $SUDO rc-update add docker default >/dev/null 2>&1 || true
        $SUDO service docker start >/dev/null 2>&1 || true
    fi
    have_docker || die "Docker was installed but is still not on PATH"
}

docker_ok() { docker info >/dev/null 2>&1; }

uninstall() {
    purge=${1:-}
    if docker ps -a --format '{{.Names}}' | grep -qx "$NAME"; then
        say "Removing the container $NAME (state stays in the volume $VOLUME)."
        docker rm -f "$NAME" >/dev/null
    else
        say "No container named $NAME."
    fi
    if docker ps -a --format '{{.Names}}' | grep -qx "$DESKTOP_NAME"; then
        say "Removing the sidecar container $DESKTOP_NAME."
        docker rm -f "$DESKTOP_NAME" >/dev/null
    fi
    if [ "$purge" = "--purge" ]; then
        say "Deleting the volume $VOLUME — every bot, session and stored credential in it."
        docker volume rm "$VOLUME" >/dev/null 2>&1 || say "The volume was already gone."
    fi
    say "Done. To remove the image as well: docker rmi $IMAGE:$TAG"
    exit 0
}

need_root
case "${1:-}" in
    --uninstall) uninstall "${2:-}" ;;
    -h|--help) sed -n '2,35p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    --with-agent-desktop) AGENT_DESKTOP=1 ;;
    --without-agent-desktop) AGENT_DESKTOP=0 ;;
    "") ;;
    *) die "unknown option: $1 (try --help)" ;;
esac

have_docker || install_docker
docker_ok || die "the Docker daemon is not running (start it, then run this again)"

# What running one full host needs, said before the download and measured where the runtime can
# answer. Memory is Docker's own budget (the daemon's VM on a Mac, the machine on Linux), not the
# host's total; disk is the data root the image lands in.
say "Requirements: Docker with Linux containers; 2 GB of memory for Docker; about 3 GB free on the"
say "Docker data root; port $PORT free on $BIND."
os_type=$(docker info --format '{{.OSType}}' 2>/dev/null || printf '')
case "$os_type" in
    linux|'') : ;;
    *) die "this Docker runs $os_type containers; the Dunebot image is a Linux container — switch the runtime to Linux containers" ;;
esac
mem=$(docker info --format '{{.MemTotal}}' 2>/dev/null || printf '0')
case "$mem" in ''|*[!0-9]*) mem=0 ;; esac
if [ "$mem" -gt 0 ] && [ "$mem" -lt 2147483648 ]; then
    say "warning: Docker has $((mem / 1024 / 1024)) MB of memory; give it at least 2 GB (4 GB for more than one bot) or a bot will be killed mid-turn."
fi
data_root=$(docker info --format '{{.DockerRootDir}}' 2>/dev/null || printf '/var/lib/docker')
free_kb=$(df -Pk "$data_root" 2>/dev/null | awk 'NR==2 {print $4}')
case "$free_kb" in ''|*[!0-9]*) free_kb=0 ;; esac
if [ "$free_kb" -gt 0 ] && [ "$free_kb" -lt 3145728 ]; then
    say "warning: $((free_kb / 1024)) MB free under $data_root; the image and its data need about 3 GB."
fi
if command -v ss >/dev/null 2>&1 && ss -ltn 2>/dev/null | grep -q "[:.]$PORT "; then
    say "warning: something already listens on port $PORT; the container cannot publish it — stop it, or set DUNE_PORT."
elif command -v lsof >/dev/null 2>&1 && lsof -iTCP:"$PORT" -sTCP:LISTEN >/dev/null 2>&1; then
    say "warning: something already listens on port $PORT; the container cannot publish it — stop it, or set DUNE_PORT."
fi

# Images are published per platform. The plain tag is a multi-arch list where both arches exist; where
# one is missing it falls back to "<tag>-<platform>". Ask the registry which it is, so an arm64 host
# never pulls an amd64 binary and dies with "exec format error" three steps later.
host_platform() {
    case "$(uname -m)" in
        x86_64|amd64) printf '%s\n' amd64 ;;
        aarch64|arm64) printf '%s\n' arm64 ;;
        *) die "no Dunebot image for $(uname -m): only amd64 and arm64 hosts are supported" ;;
    esac
}

# Prints the tag this host should run, preferring the multi-arch tag.
tag_for_host() {
    repo=$1
    tag=$2
    plat=$(host_platform)
    if docker manifest inspect "$repo:$tag" >/dev/null 2>&1; then
        if docker manifest inspect "$repo:$tag" 2>/dev/null | grep -q "\"architecture\": *\"$plat\""; then
            printf '%s\n' "$tag"
            return 0
        fi
    fi
    if docker manifest inspect "$repo:$tag-$plat" >/dev/null 2>&1; then
        printf '%s\n' "$tag-$plat"
        return 0
    fi
    printf '%s\n' "$tag"
}

# Whether a tag really carries a build for this architecture. Answers a plain question with a plain
# answer: an unreachable registry is "not known", which is treated as yes so a pull can have its say.
carries_platform() {
    repo=$1
    tag=$2
    plat=$3
    listing=$(docker manifest inspect "$repo:$tag" 2>/dev/null) || return 0
    printf '%s' "$listing" | grep -q "\"architecture\": *\"$plat\"" && return 0
    printf '%s' "$listing" | grep -q "\"architecture\"" || return 0
    return 1
}

PLATFORM=$(host_platform)
TAG=$(tag_for_host "$IMAGE" "$TAG")

say "Pulling $IMAGE:$TAG ($PLATFORM host)"
docker pull "$IMAGE:$TAG" >/dev/null || die "could not pull $IMAGE:$TAG for $PLATFORM"

if docker ps -a --format '{{.Names}}' | grep -qx "$NAME"; then
    say "Replacing the existing container $NAME — its state is in the volume $VOLUME."
    docker rm -f "$NAME" >/dev/null
fi

# The sidecar, when asked for: one network, one token, no published port. The token is reused across
# upgrades — it is read back from the running container — so a re-run never invalidates a host that
# is already talking to it.
DESKTOP_ENV=""
NETARG=""
# Turning it off has to actually take it away: an old sidecar left running would keep a stale token
# and a second Chromium on the host.
if [ "$AGENT_DESKTOP" != "1" ] && docker ps -a --format '{{.Names}}' | grep -qx "$DESKTOP_NAME"; then
    say "Removing the sidecar $DESKTOP_NAME (this run did not ask for it)"
    docker rm -f "$DESKTOP_NAME" >/dev/null
fi
if [ "$AGENT_DESKTOP" = "1" ]; then
    if docker image inspect "$DESKTOP_IMAGE:$DESKTOP_TAG" >/dev/null 2>&1; then
        say "Using the sidecar image already on this host: $DESKTOP_IMAGE:$DESKTOP_TAG"
    else
        DESKTOP_TAG=$(tag_for_host "$DESKTOP_IMAGE" "$DESKTOP_TAG")
        # The sidecar is built for one architecture today. Starting a foreign binary would fail a few
        # seconds later with a message about exec format; say what is actually happening instead, and
        # install the rest of the host anyway — the bot computer works without the sidecar.
        if ! carries_platform "$DESKTOP_IMAGE" "$DESKTOP_TAG" "$PLATFORM"; then
            say "The accessibility sidecar has no $PLATFORM build yet, so this run installs the host without it. The bot computer still works; only native-app accessibility is missing."
            AGENT_DESKTOP=0
        else
            say "Pulling $DESKTOP_IMAGE:$DESKTOP_TAG (the accessibility sidecar)"
            docker pull "$DESKTOP_IMAGE:$DESKTOP_TAG" >/dev/null \
                || die "could not pull $DESKTOP_IMAGE:$DESKTOP_TAG"
        fi
    fi
fi
if [ "$AGENT_DESKTOP" = "1" ]; then
    docker network inspect "$NETWORK" >/dev/null 2>&1 || docker network create "$NETWORK" >/dev/null

    TOKEN=${DUNE_DESKTOP_TOKEN:-}
    if [ -z "$TOKEN" ] && docker ps -a --format '{{.Names}}' | grep -qx "$DESKTOP_NAME"; then
        TOKEN=$(docker inspect "$DESKTOP_NAME" --format '{{range .Config.Env}}{{println .}}{{end}}' 2>/dev/null \
            | sed -n 's/^DESKTOPD_TOKEN=//p' | head -1)
    fi
    [ -n "$TOKEN" ] || TOKEN=$(openssl rand -hex 24 2>/dev/null || head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')
    [ -n "$TOKEN" ] || die "could not generate a token for the sidecar (set DUNE_DESKTOP_TOKEN)"

    if docker ps -a --format '{{.Names}}' | grep -qx "$DESKTOP_NAME"; then
        say "Replacing the existing sidecar $DESKTOP_NAME"
        docker rm -f "$DESKTOP_NAME" >/dev/null
    fi
    say "Starting $DESKTOP_NAME on the network $NETWORK (no published port)"
    docker run -d --name "$DESKTOP_NAME" --restart unless-stopped --network "$NETWORK" \
        --shm-size 1g \
        -e DESKTOPD_TOKEN="$TOKEN" \
        # A real page, not `about:blank`: the sidecar's health is `agent-desktop status`, which reports
        # absent when no browser page is open — so a blank start made a healthy sidecar look broken.
        -e DESKTOPD_DISPLAY=:99 -e DESKTOPD_GEOMETRY=1440x900x24 -e DESKTOPD_START_URL=https://example.com \
        "$DESKTOP_IMAGE:$DESKTOP_TAG" >/dev/null || die "docker run failed for the sidecar"
    DESKTOP_ENV="-e DUNED_DESKTOP_URL=http://$DESKTOP_NAME:8791 -e DESKTOPD_TOKEN=$TOKEN"
    NETARG="--network $NETWORK"
fi

if [ "$BIND" != "127.0.0.1" ] && [ "$BIND" != "::1" ]; then
    printf '\nSECURITY WARNING: DUNE_BIND=%s exposes a plaintext HTTP service. Passwords and traffic\n' "$BIND"
    printf 'may be observed by other devices on the network. Continue only on a trusted LAN or behind HTTPS.\n\n'
fi

say "Starting $NAME on $BIND:$PORT"
# The published address as Docker spells it: an IPv6 literal needs its brackets.
case "$BIND" in
    *:*) PUBLISH="[$BIND]:$PORT:8788" ;;
    *) PUBLISH="$BIND:$PORT:8788" ;;
esac
# Two operator switches that change nothing until they are set. Passed through under the names the
# daemon itself reads, so the documented opt-in is reachable without editing the container by hand.
OPT_ENV=""
if [ -n "${DUNED_ALLOW_PRIVATE_BARK:-}" ]; then
    OPT_ENV="$OPT_ENV -e DUNED_ALLOW_PRIVATE_BARK=$DUNED_ALLOW_PRIVATE_BARK"
fi
if [ -n "${DUNED_AUTH_REQUESTS_PER_MINUTE:-}" ]; then
    OPT_ENV="$OPT_ENV -e DUNED_AUTH_REQUESTS_PER_MINUTE=$DUNED_AUTH_REQUESTS_PER_MINUTE"
fi
# shellcheck disable=SC2086
docker run -d --name "$NAME" --restart unless-stopped \
    -p "$PUBLISH" \
    -e DUNE_HOME=/data -e DUNED_HOME=/data -e HOME=/data \
    -e TZ=Europe/Berlin -e DUNE_BROWSER_TIMEZONE=Europe/Berlin \
    -e DUNED_PORT=8788 -e DUNED_BIND=0.0.0.0 -e DUNED_ALLOW_NON_LOOPBACK=1 \
    -e OPENCODE_DISABLE_AUTOUPDATE=1 \
    $NETARG \
    $DESKTOP_ENV \
    $OPT_ENV \
    -v "$VOLUME:/data" \
    "$IMAGE:$TAG" >/dev/null || die "docker run failed"

say "Waiting for the host to answer (up to ${HEALTH_TIMEOUT}s)"
waited=0
until curl -fsS -m 3 "http://127.0.0.1:$PORT/v1/health" >/dev/null 2>&1; do
    sleep 2
    waited=$((waited + 2))
    if [ "$waited" -ge "$HEALTH_TIMEOUT" ]; then
        say "It has not answered yet. Read the log: docker logs --tail 50 $NAME"
        die "host did not become healthy in ${HEALTH_TIMEOUT}s"
    fi
done

LAN=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -n "${LAN:-}" ] || LAN="<this host's address>"

# Printed with printf, not a heredoc: a heredoc expands backticks and `$(…)` in its body, and an
# earlier version of this script ran a `tailscale serve` it was only supposed to *print*. Nothing in
# this output is executed.
printf '\nDunebot is running.\n\n'
printf '  On this machine      http://127.0.0.1:%s/app\n' "$PORT"
if [ "$BIND" = "127.0.0.1" ] || [ "$BIND" = "::1" ]; then
    printf '  Network access       off by default; this host only listens on %s\n\n' "$BIND"
else
    printf '  From your network    http://%s:%s/app      (the host listens on %s)\n\n' "$LAN" "$PORT" "$BIND"
    printf '  SECURITY WARNING: this service uses plaintext HTTP. Only expose it on a trusted LAN,\n'
    printf '  or put it behind HTTPS. Anyone on the network may observe passwords and traffic.\n\n'
fi
printf '  First run: open the host URL above. The setup page asks for a username and password — that account\n'
printf '  is the only one, and it is what every app signs in with. Then install a built-in harness in\n'
    printf '  Settings -> Agent runtimes, and choose a model for a bot.\n\n'
if [ "$BIND" = "127.0.0.1" ] || [ "$BIND" = "::1" ]; then
    printf '  Devices on your network cannot reach this loopback-only host. Use Tailscale/HTTPS,\n'
    printf '  or deliberately opt in to LAN exposure with DUNE_BIND=0.0.0.0.\n\n'
else
    printf '  The apps connect to this host with the same address, on the server screen:\n'
    printf '  http://%s:%s\n\n' "$LAN" "$PORT"
fi
printf '  State lives in the Docker volume %s — an upgrade is this command again, nothing is lost.\n' "$VOLUME"
printf '  Tailscale instead of an open port? Run: tailscale serve --bg %s — that puts this behind the\n' "$PORT"
printf '  tailnet, prints the name to use, and keeps the port closed to the rest of the network.\n'
printf '  Reverse proxy instead? The default loopback binding is already suitable for a local proxy.\n'
printf '  To deliberately expose on the LAN, run with DUNE_BIND=0.0.0.0 after reviewing the warning.\n\n'
printf '  Logs     docker logs -f %s\n' "$NAME"
if [ "$AGENT_DESKTOP" = "1" ]; then
    printf '\n  Bot desktop accessibility is on: %s runs beside this host with no published port.\n' "$DESKTOP_NAME"
    printf '  Each bot can then address native apps by element: GET /v1/bots/<bot>/desktop/health\n'
    printf '  Remove it on the next run: curl -fsSL https://dunebot.app/install | sh -s -- --without-agent-desktop\n'
else
    printf '\n  Native-app accessibility is off. To add it: curl -fsSL https://dunebot.app/install | sh -s -- --with-agent-desktop\n'
fi
printf '  Stop     docker stop %s\n' "$NAME"
printf '  Upgrade  curl -fsSL https://dunebot.app/install | sh\n'
printf '  Remove   ... | sh -s -- --uninstall      (add --purge to delete the bots with it)\n'
