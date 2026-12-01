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

### Which install do you want?

| You have… | Run | What is exposed |
|---|---|---|
| A Tailscale account, and the devices that should reach this host are on your tailnet | `TS_AUTHKEY=tskey-auth-… docker compose -f compose.yaml -f compose.tailnet.yaml up -d` | HTTPS on the tailnet only — **no host port is published** (§4) |
| No tailnet — this machine only, or LAN-only | `docker compose up -d` | `127.0.0.1:8788` published on host loopback |

Two honest notes on the LAN row. The published port speaks **plain HTTP**: on loopback that is the
right default (the machine itself is the boundary), but it means everything on that TCP socket is
readable by whatever can reach it. To put it on your LAN, publish one interface instead of loopback
(`-p 192.168.1.10:8788:8788` with `docker run`, or edit `ports:` in `compose.yaml`) and know what
that buys everyone on that network: they can reach the sign-in page, try passwords against it, and
read `/v1/health`. On a LAN-only host the password is the whole perimeter. It stays as safe as your LAN. If the devices that should reach the host
are on different networks, or you want it gone from the LAN entirely, that is exactly what the
tailnet profile is for — and Tailscale stays optional; nothing in the default install needs it.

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

## 4. Put it on your tailnet

`compose.tailnet.yaml` is an **overlay** on `compose.yaml` — Tailscale is optional, and the default
install above never needs it. The overlay does two things: `duned` publishes **no host port at all**
(the `!reset` deletes the loopback publish), and an official `tailscale/tailscale` sidecar joins
your tailnet, proxies `https://<host>.<tailnet>.ts.net` to `http://duned:8788`, and terminates TLS
with a certificate issued by the tailnet itself. No self-signed certificate, no extra proxy, and —
because everything the app serves is under one path on that hostname — the web sign-in, the API and
the SSE stream all share one origin, which is what they require.

Two commands. The second time you run it, the key is only needed if the state volume is gone:

```sh
cd deploy/docker

# create a key first: https://login.tailscale.com/admin/settings/keys → Generate auth key
TS_AUTHKEY=tskey-auth-… docker compose -f compose.yaml -f compose.tailnet.yaml up -d

docker compose ps                       # duned: healthy · dunebot-tailscale: healthy
docker exec dunebot-tailscale tailscale status
curl https://<host>.<tailnet>.ts.net/v1/health    # from any other tailnet device
```

Where the serve config lives: `tailscale/serve.json` in this directory, mounted read-only into the
sidecar at `/config/serve.json` and named by `TS_SERVE_CONFIG`. On start containerboot (the
official image's entrypoint) replaces `${TS_CERT_DOMAIN}` in that file with this node's FQDN and
applies it through tailscaled's Local API; the applied copy is kept in tailscaled's own state, so
it survives a restart and is re-applied if you edit the file. The config maps
`${TS_CERT_DOMAIN}:443 → http://duned:8788` with `HTTPS: true` and `AllowFunnel: false` — nothing
is served to the internet, `Funnel` is explicitly off.

### What the auth key needs

| Want | Key setting | Notes |
|---|---|---|
| The normal case: a durable node that survives restarts | **Reusable**, unticked ephemeral | One key minting works; `TS_AUTH_ONCE=true` (set in the overlay) means login happens once and the state volume keeps the node, so later `up -d` runs need no key. |
| A tagged node, because your ACLs expect one | reusable + the tag(s) in the key, or `TS_EXTRA_ARGS=--advertise-tags=tag:server` | |
| Ephemeral (node vanishes from the tailnet when the container stops) | tick **Ephemeral** when creating the key | That is the whole switch — the overlay does not change. State keeps the certificate; the node is what disappears. |

Serving an `https://` name needs the tailnet's HTTPS feature (`MagicDNS` + `HTTPS` on the DNS page
of the admin console — both are defaults). The sidecar's `/readyz` healthcheck only turns healthy
once a certificate exists, so `docker compose ps` tells you when the name is actually servable.

### First boot, step by step

1. `docker compose up` starts `duned` first; it binds `0.0.0.0:8788` **inside the compose network**
   and logs `duned: host reachable only on the tailnet — 0.0.0.0:8788 is served by the tailscale
   sidecar (DUNED_TRUST_PROXY=tailscale); no host port is published`.
2. The sidecar authenticates with the key, joins, and registers as `dunebot` (`TS_HOSTNAME`).
3. It applies the serve config and requests the certificate for `dunebot.<your-tailnet>.ts.net`;
   `docker compose ps` shows `dunebot-tailscale` healthy when a cert exists.
4. From another tailnet device: `curl https://dunebot.<your-tailnet>.ts.net/v1/health` → `{"status":"ok",…}`.
   The browser at `https://dunebot.<your-tailnet>.ts.net/app` is the sign-in page.

If the hostname `dunebot` is **taken** in your tailnet, Tailscale registers the node under a
variant (`dunebot-1`), and the certificate follows that name. Read the real name with
`docker exec dunebot-tailscale tailscale status --json | grep DNSName`, then set
`DUNED_PUBLIC_HOST=dunebot-1.<your-tailnet>.ts.net` so the sign-in page and the app agree on the
address, then re-run. Either way you enter with the account you created:
`docker exec duned duned user add <name>`, then sign in at `https://<the real name>/app`.

### Rotate the key

The key is used only at login. To replace it: `docker compose down` (keeps both volumes), generate
a new key, `up -d` with it. The old key can be revoked in the admin console immediately after —
the node is already logged in and stays logged in on its state. To force a re-login without
losing the node (same IP, same certificate):

```sh
docker compose exec dunebot-tailscale tailscale logout
docker compose restart dunebot-tailscale
```

Losing the state volume is the only way to get a *new node* (`docker volume rm dunebot_tailscale-state`, or `down -v`): new node id, new IP, same hostname because that is `TS_HOSTNAME`.

### The threat model, in two sentences

The tailnet is the perimeter: `docker compose ps` shows no port mapping for `duned`, and the
sidecar's serve config turns `Funnel` off, so nothing is reachable from the internet — not the
pairing page, not the API, not `/v1/health`. What can reach the app is exactly what your tailnet
admits (an auth key, a shared-out device, an ACL change), and `duned` still requires a pairing
code or a sign-in on top of that; Tailscale ACLs are where you tighten it further if the whole
tailnet should not see this host.

The sidecar's price is in the size table below (§6). `duned` itself is unchanged by the profile:
same image, same volume, same healthcheck — only its published port and two environment variables
differ (`DUNED_TRUST_PROXY=tailscale`, and the image's blanket `DUNED_ALLOW_NON_LOOPBACK=1`
switched back off in favour of the named one).

---

## 5. Adding a harness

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

## 6. Size and limits

Measured on `linux/amd64`, `docker images` / `docker image inspect` (compressed size is what a pull
transfers; the numbers below are the uncompressed image as Docker stores it locally):

Measured with Docker 29.1.3 on `linux/amd64` (the `duned` build is `linux/arm64`-capable and built by
CI; see "Building"). "On disk" is what `docker images` reports; "to pull" is the compressed layers a
`docker pull` transfers.

| Tag | Base (on disk) | `docker images` size | Compressed (pull) | Notes |
|---|---|---|---|---|
| `slim` | `gcr.io/distroless/static-debian12:nonroot` (6.2 MB) | **19 MB** | **4.8 MB** | one static binary: `duned` 0.11.2, 8.5 MB stripped |
| `full` | `docker.io/library/alpine:3.22` (12.9 MB) | **461 MB** | **120 MB** | + `opencode` 2.4.3 (musl, 262 MB single binary) + `bash`, `git`, `libstdc++`, `tini` |
| sidecar (tailnet profile, not an image of this repo) | `tailscale/tailscale:v1.104.7` (alpine) | **64 MB** | **~60 MB** | official Tailscale image, added as a second container by `compose.tailnet.yaml`; userspace networking (no `NET_ADMIN`, no `/dev/net/tun`, no kernel changes); ~30 MB idle RSS |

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

## 7. Verify what the image carries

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

## 8. Building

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

## 9. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `duned refuses to bind 0.0.0.0` | `DUNED_BIND` set without `DUNED_ALLOW_NON_LOOPBACK=1` | Set both (the image already does) — or drop `DUNED_BIND` on a host install |
| Health: `unhealthy` right after start | the service has not finished its first boot | `start_period` is 10s; check `docker logs duned` |
| `docker stop` takes 10s | running an OLD image built before SIGTERM handling | rebuild; new images exit 0 on SIGTERM |
| `duned user add` says the state directory is not writable | run it as the service user, inside the container | `docker exec -it duned duned user add mo` |
| Apps cannot connect but health is fine | `DUNED_PUBLIC_HOST` is `localhost`, or no `tailscale serve` in front | set the tailnet name; serve 443 → `127.0.0.1:8788` |
| Harness turns fail with "spawn opencode" | `slim` tag: no harness by design | use `:full`, or add the binary (§5) |
| `compose` refuses: "required variable TS_AUTHKEY is missing" | the tailnet overlay is in use but no key was set | run with `TS_AUTHKEY=tskey-auth-… ` in front of the command (§4); the default profile needs nothing |
| `dunebot-tailscale` restarts, logs `invalid key` | the auth key is wrong, expired or already used up | generate a new one and `up -d` again (a reusable key survives restarts only while state exists) |
| `dunebot-tailscale` unhealthy, `duned` healthy | the certificate is not issued yet (or MagicDNS/HTTPS is off in the tailnet) | wait for `start_period` (60 s); check the tailnet's DNS page; `docker logs dunebot-tailscale` |
| The URL shows a different hostname than `TS_HOSTNAME` | the name was taken; Tailscale registered `dunebot-1` | read the real name: `docker exec dunebot-tailscale tailscale status --json` (§4) |
