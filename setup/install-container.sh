#!/bin/sh
# Dunebot host installer — one command, one container.
#
#   curl -fsSL https://macblizzard.github.io/dunebot-releases/install.sh | sh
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
# It binds the host's own address on port 8788 — one host address for everyone, stated plainly in the
# output rather than hidden. A private deployment puts a reverse proxy or `tailscale serve` in front;
# DUNE_BIND=127.0.0.1 and DUNE_PORT change what it binds.
#
# Re-running is an upgrade. `--uninstall` removes the container and keeps state; `--uninstall --purge`
# removes the volume as well.
#
# Environment:
#   DUNE_TAG=full-0.21        the image tag (default: latest)
#   DUNE_PORT=8788            the published port on the host
#   DUNE_BIND=0.0.0.0         the address it binds (127.0.0.1 for a proxy-only host)
#   DUNE_NAME=dunebot         the container name
#   DUNE_VOLUME=dunebot-data  the volume that holds every bot, session and credential
#   DUNE_NO_INSTALL=1         never touch the package manager; fail if Docker is missing
set -eu

IMAGE=${DUNE_IMAGE:-ghcr.io/macblizzard/dunebot}
TAG=${DUNE_TAG:-latest}
NAME=${DUNE_NAME:-dunebot}
VOLUME=${DUNE_VOLUME:-dunebot-data}
PORT=${DUNE_PORT:-8788}
BIND=${DUNE_BIND:-0.0.0.0}
HEALTH_TIMEOUT=${DUNE_HEALTH_TIMEOUT:-120}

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
    -h|--help) sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    "") ;;
    *) die "unknown option: $1 (try --help)" ;;
esac

have_docker || install_docker
docker_ok || die "the Docker daemon is not running (start it, then run this again)"

say "Pulling $IMAGE:$TAG"
docker pull "$IMAGE:$TAG" >/dev/null || die "could not pull $IMAGE:$TAG"

if docker ps -a --format '{{.Names}}' | grep -qx "$NAME"; then
    say "Replacing the existing container $NAME — its state is in the volume $VOLUME."
    docker rm -f "$NAME" >/dev/null
fi

say "Starting $NAME on $BIND:$PORT"
docker run -d --name "$NAME" --restart unless-stopped \
    -p "$BIND:$PORT:8788" \
    -e DUNE_HOME=/data -e DUNED_HOME=/data -e HOME=/data \
    -e DUNED_PORT=8788 -e DUNED_BIND=0.0.0.0 -e DUNED_ALLOW_NON_LOOPBACK=1 \
    -e OPENCODE_DISABLE_AUTOUPDATE=1 \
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
printf '  From your network    http://%s:%s/app      (the host listens on %s)\n\n' "$LAN" "$PORT" "$BIND"
printf '  First run: open either URL. The setup page asks for a username and password — that account\n'
printf '  is the only one, and it is what every app signs in with. Then install a built-in harness in\n'
printf '  Settings -> Providers, and pick a model for a bot.\n\n'
printf '  The apps connect to this host with the same address, on the server screen:\n'
printf '  http://%s:%s\n\n' "$LAN" "$PORT"
printf '  State lives in the Docker volume %s — an upgrade is this command again, nothing is lost.\n' "$VOLUME"
printf '  Tailscale instead of an open port? Run: tailscale serve --bg %s — that puts this behind the\n' "$PORT"
printf '  tailnet, prints the name to use, and keeps the port closed to the rest of the network.\n'
printf '  Reverse proxy instead? Re-run with DUNE_BIND=127.0.0.1 so only the proxy can reach it.\n\n'
printf '  Logs     docker logs -f %s\n' "$NAME"
printf '  Stop     docker stop %s\n' "$NAME"
printf '  Upgrade  curl -fsSL https://macblizzard.github.io/dunebot-releases/install.sh | sh\n'
printf '  Remove   ... | sh -s -- --uninstall      (add --purge to delete the bots with it)\n'
