# Dunebot in a container

The container runs `duned` only: the account sign-in, the device registry, conversations and the web app.
The full deployment detail lives in [`deploy/docker/README.md`](../deploy/docker/README.md); this page
states the account rules, because they are the same inside a container as on a host.

## One way in

There is **no pairing code** in any image. A container is entered with an account:

```sh
docker compose exec -it duned duned user add mo   # prompts twice, echo off
```

Then sign in from the app or from `http://<host>:8788/app` with:

- the host's address (`DUNED_PUBLIC_HOST`, or its tailnet name behind `tailscale serve`),
- the username,
- the password set above.

`duned pair` is retired: it prints the sentence that names `duned user add` and exits non-zero.
`POST /v1/pair/start`, `/v1/pair/claim` and `/v1/pair/host` answer `410 Gone` with the same sentence.

## The first user, and recovery

- **Create it:** `docker exec -it duned duned user add <name>`. The daemon never creates a default
  account and never prints a password.
- **Reset it:** `docker exec -it duned duned user reset <name>` — a new password and every session of
  that user is revoked, in one command. There is no `user delete` on purpose.
- **List it:** `docker exec duned duned user list` — names and session counts, never secrets.

## Already-paired devices

An app that was paired before pairing was removed keeps its `{device_id, refresh_token}` record in the
Keychain. The container still exchanges it at `POST /v1/token`, so upgrading the image does not sign it
out. It appears in the account's device list and can be revoked there; nothing can mint a new pair.

## What the container does not change

- `duned` speaks plaintext on its port. Publishing it beyond loopback needs a TLS proxy; the documented
  shape is `tailscale serve`.
- The container installer binds the published port to `127.0.0.1` by default. To expose it on your
  LAN, set `DUNE_BIND=0.0.0.0` deliberately; the installer prints a warning because this carries
  passwords and conversation traffic over plaintext HTTP. Prefer Tailscale Serve or another HTTPS
  reverse proxy for access from other devices.
- On a LAN-only host the **password is the perimeter**: there is no tailnet identity in front of the
  port and no second factor behind it (`docs/ACCOUNTS.md` §4–§5).

## Keeping the four harnesses current

The full image bakes OpenCode, OhMyPi (`omp`), Codex and DeepSeek Harness (`dsh`), each pinned by
`ARG *_VERSION` in `deploy/docker/Dockerfile.full` (with a checksum beside the two release downloads).
The pin is deliberate — an agent that changes under the owner is not a feature — but a pin nobody
looks at becomes a year-old agent, and a bot that cannot reach a model its harness has learned to
speak to is a bug the owner feels first.

    python3 Tools/release/check_harness_pins.py          # prints pinned vs upstream, exit 1 on drift

The host image also installs **pywinrm** (with its requests-ntlm, spnego and cryptography stack) into Python 3.12 site-packages by default, so a bot can run WinRM/PSRP commands against Windows machines without any extra pip install.
    python3 Tools/release/check_harness_pins.py --json   # for a schedule to diff

From a running host, `GET /v1/harness` reports the same comparison per driver (the binary's own
`--version` against the pin the image published), and `POST /v1/harness/{driver}/update` installs the
newest release into `/data/harness/bin` on the volume — which `PATH` puts before the image's copy,
so it survives the next container. `codex` and `dsh` are npm packages and update with the `npm` the
full image carries (the one that came with its Node tree, linked onto `PATH`), so all four update
in place; `opencode` and `omp` have no npm package at all (musl release binaries), so they take the
vendor's release download instead. The pins are what a fresh container starts with, not a ceiling.

Three readings matter:

* **DRIFT** — upstream is ahead. Update the `ARG`, recompute the checksum the Dockerfile verifies
  against, rebuild, then confirm the driver still answers: `duned harness probe <driver>`.
* **in step** — nothing to do.
* **pinned is NEWER than the published release** — the Dockerfile follows a repo whose tags are not
  the ones upstream publishes. Look at the source, do not "fix" the number.

A version's checksum lives beside its pin exactly so an update cannot quietly ship a different
binary: the build fails rather than installing something unverified.
