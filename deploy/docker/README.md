# duned in a container

One plain Docker container that runs Dunebot's host service, `duned` — account sign-in, the device
registry, short-lived WS tickets and the relay front door — on Linux, macOS and Windows, on **amd64** and
**arm64**. Nothing has to be installed on the host: no Rust, no Python, no engine toolchain, no
`tailscale` binary.

| | `duned` host install | this container |
|---|---|---|
| What you install | `install.sh` + systemd/launchd + `/opt/dune` + `/etc/dune` | Docker, then one `docker compose up` |
| Runtime on the host | the binary | nothing (the container is the whole runtime) |
| State | `/var/lib/duned` | the `duned-data` volume, one `/data` directory |
| Platforms | Linux, macOS | Linux, macOS, Windows — amd64 and arm64 |

Two tags:

* **`slim`** — `duned` only, on `distroless/static`. **19 MB on disk, 4.8 MB to pull.** Use it when the
  engine and the harness already run somewhere you trust (this is the normal Dunebot shape: the engine
  on your Mac, `duned` in a container on a small always-on box).
* **`full`** — `duned` + the first harness, `opencode`, on `alpine`. **461 MB on disk, 120 MB to pull**,
  and 262 MB of that is the harness's own single binary. Use it when you want the container to be the
  *whole* host: a bot that can read a repo, run a command and answer, with nothing on the machine
  underneath it.

Both images carry **no Python and no Node**. The daemon is a single static Rust binary
(`not a dynamic executable`), and the harness is a single self-contained binary.

---

## 1. Run it

### docker compose (recommended)

From a checkout of this repository:

```sh
cd deploy/docker
docker compose up -d          # builds the slim image from this checkout the first time
docker compose ps             # STATUS: Up (healthy)
open http://127.0.0.1:8788/setup   # first boot: the owner's account, and how the host is reached
```

`/setup` is served only while there is no account. It creates the first owner, records the connection
mode (this computer / LAN, or the tailnet sidecar) and the host's display name, then disappears for
good — every `/app` page is its own after that, and the browser it was completed in is signed in.

A host with no browser near it makes the account on the command line instead:

```sh
docker compose exec -it duned duned user add mo   # prompts twice; the first account
```

`compose.yaml` publishes `127.0.0.1:8788` on the host and keeps state in the named volume
`duned-data`. To use the published image instead of a local build, `docker compose pull` first (the
GHCR package may be private — `docker login ghcr.io` with a token that can read packages).

### docker run

```sh
docker run -d --name duned \
  --restart unless-stopped \
  -p 127.0.0.1:8788:8788 \
  -v duned-data:/data \
  -e DUNED_PUBLIC_HOST=my-host.tailnet-name.ts.net \
  -e DUNED_ENGINE_WS=ws://host.docker.internal:9121/api/ws \
  --add-host host.docker.internal:host-gateway \
  ghcr.io/macblizzard/dunebot:slim
```

`--add-host host.docker.internal:host-gateway` is what makes an engine running on the host reachable
from inside the container on Linux; Docker Desktop (macOS/Windows) has that name built in.

### On each platform

| Host | amd64 | arm64 | Notes |
|---|---|---|---|
| **Linux** | `docker compose up -d` | same | Any distro. On a NAS/CloudHome (arm64) the `linux/arm64` image runs natively. `--add-host …host-gateway` is needed for a host-side engine. |
| **macOS** | builds under emulation | native (Apple silicon) | Docker Desktop or Colima. An engine on the *host* is reachable at `host.docker.internal`; keep `DUNED_ENGINE_WS` pointing there. |
| **Windows** | native | native (WSL2) | Docker Desktop with the WSL2 backend. Keep the volume on the Linux side (`duned-data`), not a bind mount into `C:\`. |

The image is multi-arch: `docker pull ghcr.io/macblizzard/dunebot:slim` on an arm64 host gets the
arm64 image. Building it yourself on the wrong architecture needs buildx (`--platform linux/arm64`
with QEMU, or a native arm64 machine) — see "Building" below.

---

## 2. Where state lives, and how to back it up

Everything the service owns is inside **`/data`**, which is the `VOLUME` in both images and the
`duned-data` volume in compose:

```
/data/bridge.db        SQLite (WAL): users, sessions, legacy devices, hashed tokens
/data/bridge.db-wal    its WAL
/data/bridge.salt      per-host salt for legacy refresh-token hashing (never leaves the volume)
/data/local.token      the local CLI bearer, 0600 — what `duned status` and the bundled scripts send
/data/audit.jsonl      one bounded JSON-lines file: who did what, how long, how many bytes
/data/attachments/     files the apps sent and attached
/data/.env             integration keys (voice, browser, Composio) — only if you add them
/data/bots/            per-bot harness bindings and working directories (the `full` tag uses this)
```

Back it up by copying the volume while the service is stopped, so the WAL is checkpointed:

```sh
docker stop duned
docker run --rm -v duned-data:/data -v "$PWD":/backup alpine \
  tar czf /backup/duned-$(date +%F).tar.gz -C /data .
docker start duned
```

Restore the same way, into an empty volume:

```sh
docker volume create duned-data
docker run --rm -v duned-data:/data -v "$PWD":/backup alpine \
  tar xzf /backup/duned-2026-11-29.tar.gz -C /data
```

The one file that must never be published is `bridge.salt`: with it and `bridge.db`, a copy of the
volume is enough to forge refresh tokens for every device paired before pairing was removed.

---

## 3. Create the account and sign in

There is **one way in**: a username and a password. Create the first account inside the container —
this is the only account the image does not create for you, and it never prints a password:

```sh
docker exec -it duned duned user add mo   # prompts twice, echo off
```

Then open the host in the app or the web app and sign in with that username and password. There is no
pairing code to mint: `duned pair` is retired and says so, and `/v1/pair/*` answers `410 Gone`.
Requirements:

* **`DUNED_PUBLIC_HOST`** must be the name the apps dial — this host's tailnet name, not `localhost`.
* The apps need **HTTPS** on that name. `duned` speaks plain HTTP on its port, so put
  `tailscale serve` in front of it (the standard Dunebot shape):

  ```sh
  tailscale serve --bg --https=443 http://127.0.0.1:8788
  ```

  With the port published on host loopback (the compose default), `tailscale serve` is reachable and
  nothing else is.
* **The engine is separate.** `DUNED_ENGINE_WS` must point at its WebSocket API (`9121` by default).
  If the engine runs on the host, use `ws://host.docker.internal:9121/api/ws`; if it runs in another
  container, use that container's service name.

Signed-in devices appear in the account's device list (`GET /v1/account/sessions`) and can be revoked
from the apps as usual; the container changes nothing about that flow. A device paired before this
change keeps working — its saved refresh token still exchanges at `/v1/token`.

---

## 4. Adding a harness

`duned` spawns a coding-agent CLI over ACP (`docs/HARNESS.md`). The **`full`** tag already carries the
first one, `opencode`, pinned and checksum-verified:

```sh
docker run -d --name duned -p 127.0.0.1:8788:8788 -v duned-data:/data \
  ghcr.io/macblizzard/dunebot:full
docker exec duned opencode --version
docker exec duned duned harness probe opencode      # negotiate, print capabilities, exit 0
```

A bot's harness binding lives on the volume at `/data/bots/<BOTID>/harness/binding.json`:

```json
{ "harness": "opencode", "model": "anthropic/claude-sonnet-4-5" }
```

Model credentials go in `/data/.env` (inside the volume, so they survive `docker rm`):

```sh
docker exec -it duned sh -c 'umask 077; printf "ANTHROPIC_API_KEY=%s\n" "$KEY" > /data/.env'
```

On the **`slim`** tag there is no harness, by design. Two supported ways to add one:

1. **Use the full tag** (recommended — same daemon, one extra binary).
2. **Put the binary in the volume** and point the service at it, if you need a different harness or a
   version newer than the pinned one:

   ```sh
   docker cp ./opencode duned:/data/bin/opencode
   docker exec duned chmod +x /data/bin/opencode
   ```

   `duned` looks harnesses up on `PATH`; add `/data/bin` to `PATH` in `compose.yaml`'s
   `environment:` if you go this route. The slim image has no shell, so this is a `docker cp`, not an
   install script.

Nothing about a harness requires the host: the container is the machine the bot runs on.

---

## 5. Size and limits

Measured on `linux/amd64`, `docker images` / `docker image inspect` (compressed size is what a pull
transfers; the numbers below are the uncompressed image as Docker stores it locally):

Measured with Docker 29.1.3 on `linux/amd64` (the `duned` build is `linux/arm64`-capable and built by
CI; see "Building"). "On disk" is what `docker images` reports; "to pull" is the compressed layers a
`docker pull` transfers.

| Tag | Base (on disk) | `docker images` size | Compressed (pull) | Notes |
|---|---|---|---|---|
| `slim` | `gcr.io/distroless/static-debian12:nonroot` (6.2 MB) | **19 MB** | **4.8 MB** | one static binary: `duned` 0.10.0, 8.5 MB stripped |
| `full` | `docker.io/library/alpine:3.22` (12.9 MB) | **461 MB** | **120 MB** | + `opencode` 2.4.3 (musl, 262 MB single binary) + `bash`, `git`, `libstdc++`, `tini` |

The `full` size is the harness: `opencode` ships one self-contained executable, and 262 MB of the
461 MB is exactly that file. Dropping `git` and `bash` would save ~25 MB and cost a bot the ability to
read a repository or run a command, so they stay.

Limits, so nobody is surprised:

* **No shell in `slim`.** `docker exec duned sh` fails by design; use `duned status`/`duned user`
  (subcommands of the binary) for everything, and `docker logs duned` for the request log.
* **PID 1 is the daemon** in `slim` (no init) and `tini` in `full`. Both handle SIGTERM: `docker stop`
  exits 0 promptly instead of waiting ten seconds for SIGKILL.
* **Ports.** `8788` is published; `8790` (the browser/sign-in channel) stays loopback-only *inside*
  the container and is not exposed — those routes carry no device credential.
* **Architectures.** `linux/amd64` and `linux/arm64` are built and published. `linux/arm/v7` is not:
  `ring` (TLS) and the pinned `opencode` release publish no 32-bit ARM build, so the image could not
  carry a working harness, and the daemon alone is not a supported target.
* **Memory.** Idle: ~15 MB RSS for `duned`; the `full` image adds whatever the harness uses per turn.
* **Disk.** `/data` grows with attachments and the audit log; the audit file is bounded, attachments
  are not. Budget a gigabyte if you send a lot of files.

---

## 6. Verify what the image carries

These are the checks the owner's constraint is written as — run them against a built image:

```sh
# The binary is static: no libc, no interpreter.
docker run --rm --entrypoint /usr/local/bin/duned ghcr.io/macblizzard/dunebot:slim --version
docker create --name probe ghcr.io/macblizzard/dunebot:slim
docker cp probe:/usr/local/bin/duned /tmp/duned && rm -f probe
file /tmp/duned; ldd /tmp/duned
#   /tmp/duned: ELF 64-bit LSB executable, x86-64, version 1 (SYSV), statically linked, stripped
#   ldd: not a dynamic executable

# No Python, no Node — the full tag has a shell, so ask it directly:
docker run --rm --entrypoint sh ghcr.io/macblizzard/dunebot:full -c 'command -v python3 node'
#   (no output, non-zero exit: neither is installed)

# The slim tag has no shell at all, which is stronger than "no python": list the image instead.
docker run --rm --entrypoint /usr/local/bin/duned ghcr.io/macblizzard/dunebot:slim --help
```

`Tests/test_container_assets.py` asserts the same properties statically (and, with
`DUNEBOT_DOCKER_IMAGE`/`DUNEBOT_DOCKER_IMAGE_FULL` set, runs the image checks above).

---

## 7. Building

```sh
# slim, this machine's architecture
docker build -f deploy/docker/Dockerfile      -t dunebot:slim .

# full, this machine's architecture
docker build -f deploy/docker/Dockerfile.full -t dunebot:full .

# both architectures, no push
docker buildx build --platform linux/amd64,linux/arm64 -f deploy/docker/Dockerfile -t dunebot:slim .

# what CI does: multi-arch, pushed to GHCR on main and on a tag
docker buildx build --platform linux/amd64,linux/arm64 --push -f deploy/docker/Dockerfile ...
```

The build context is the **repository root** in every command above. `.github/workflows/container.yml`
runs exactly this on `main`, on `duned-v*` tags and on pull requests that touch `duned/` or this
directory, with a GHCR cache and `linux/amd64` + `linux/arm64`.

---

## 8. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `duned refuses to bind 0.0.0.0` | `DUNED_BIND` set without `DUNED_ALLOW_NON_LOOPBACK=1` | Set both (the image already does) — or drop `DUNED_BIND` on a host install |
| Health: `unhealthy` right after start | the service has not finished its first boot | `start_period` is 10s; check `docker logs duned` |
| `docker stop` takes 10s | running an OLD image built before SIGTERM handling | rebuild; new images exit 0 on SIGTERM |
| `duned user add` says the state directory is not writable | run it as the service user, inside the container | `docker exec -it duned duned user add mo` |
| Apps cannot connect but health is fine | `DUNED_PUBLIC_HOST` is `localhost`, or no `tailscale serve` in front | set the tailnet name; serve 443 → `127.0.0.1:8788` |
| Harness turns fail with "spawn opencode" | `slim` tag: no harness by design | use `:full`, or add the binary (§4) |
