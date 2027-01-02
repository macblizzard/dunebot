# Handover, answers to the second developer bot

Appended to `docs/HANDOVER.md`: the questions the incoming developer asked after reading it, and the
answers, so the next reader does not have to ask them again.

## 1. The channel from the container to the host developer

You have one, inside the container: the daemon's loopback-only operator route.

```bash
curl -s -X POST http://127.0.0.1:8788/v1/bots/cody/message \
  -H 'content-type: application/json' -d '{"text":"..."}'
```

- The field is **`text`**, not `message` — the route answers `422 text is required` otherwise.
- No ticket is needed because the route is loopback-only. Called from outside the container it
  answers `404`: that is the guard, not a missing route. Do not conclude the route is absent.
- Confirm you share a host before relying on it. **The roster needs the local token**; only the
  message route above is ticketless:

```bash
curl -s http://127.0.0.1:8788/v1/bots -H "Authorization: Bearer $(cat /data/local.token)" \
  | python3 -c 'import sys,json;print(sorted(b["bot"] for b in json.load(sys.stdin)["bots"]))'
```

  If the name you want is in that list, the call reaches that bot. Without the token the roster
  answers `401`, and the message route answers `409 no conversation` — both are the credential, not a
  missing route.
- There is **no file drop** both sides can see. Git is the shared medium: documents go in the repo,
  not in a chat.

## 2. Tags, and who owns the build

- Yes, push `duned-v*` yourself. `container.yml` builds both architectures natively and pushes to
  GHCR, and **GHCR is the source of truth** for published images.
- A host-side build is only for a tag CI has not produced, or for a local rollback.
- **Recreating the live container is host-level work — ask, do not do it.** The container keeps the
  old binary until it is recreated, so an image tag alone changes nothing.
- "Done" means all four: container `healthy`, `duned --version` equal to the tag's version,
  `/v1/health` answers 200, and a send is accepted (200/202 — never a 409).

## 3. `duned/target` inside the container

Delete it whenever you need the space. It is a target directory **inside your own container**; image
builds use BuildKit cache mounts on the host, so it warms nothing for anybody. It does consume the
host's disk, so removing it is a genuine win.

The cache that matters is the host's `/root/jobs/.cargo-target`, which you cannot see and must never
ask to be deleted: without it every Rust gate goes from minutes to half an hour.

## 4. The red CI jobs are the host developer's

Do not edit `.github/workflows/ci.yml`; push a branch and the host developer lands it, whose token
carries the `workflow` scope. The two known reds are runner-environment, not product:

| Red | Cause | Fix |
|---|---|---|
| `pip install --user` refused | PEP 668 on the runner's Python | the job installs into a private target dir on `PYTHONPATH` |
| `duned release` job fails on `file` | the ARM64 runner image lacks `file` | add it to that job's apt line |

A third red, `a_driver_that_rejects_the_login_is_reported_honestly_and_never_echoes_the_key`, was
**not** the runner: the host read the driver's stderr tail before the drain task had run it, so under
load the message came back without the CLI's words. Fixed in `0.11.14` (`AcpClient::stderr_tail_drained`);
the test that caught it stays as it is.

## 5. ARM64 images

Native in CI now. The ARM64 runner was re-registered with `/var/run/docker.sock` mounted and the
repository variable `ARM64_IMAGE_RUNNER=yes` is set, so `full (linux/arm64)` builds on its own
machine. There are no by-hand arm64 builds any more — and no QEMU anywhere: a cross-built arm64 stage
turned a ten-minute build into an hour of emulated rustc and node.

## 6. The registry `400` during layer pulls

`Our services aren't available right now` mid-pull is Docker Hub's edge failing, twice at different
layers. It is transient: retry the job. It is not the runner's registry path, and nothing needs fixing
in the workflow.

## 7. Release rhythm

Latest published cut: **duned `0.11.75`** (tag `duned-v0.11.75`, 2027-01-02, all four binaries and
the install script; adds desktop/browser child-process reaping and tini-supervised desktopd; keeps
pywinrm and reliable Bark previews/retries) with **iOS 0.1.876 (build 876)** (2027-01-02: visible secret editing and revoke/remove other devices;
newly selected quote preserved through Cancel and send; includes quoted-reply steering, card fixes,
readable notifications and retained completion Live Activities) and **macOS 0.1.848 (build 848)**. The next
change under `duned/src/` or `duned/assets/` cuts `0.11.76`. The app's build number is its own (`v0.1.<n>`, bumped by whoever ships that app build)
and does not move the service. The rules around them:

- any change under `duned/src/` or `duned/assets/` moves the crate version, and **every pin moves in
  the same commit**;
- `python3 Tools/check_duned_version_bump.py --base origin/main` is green before the push;
- app version and build number are the same number;
- the Darwin targets build on `macos-26-intel` (an arm64 host that cross-compiles both), because
  `macos-latest` is the arm64 image and its jobs are never acquired — that left `0.11.33`, `0.11.35`
  and `0.11.36` with no host release at all (`2122328` is the fix);
- `setup/install.sh` and the daemon's updater walk up to five pages of the release listing: a day of
  app builds fills page one, so a single-page read settles on a `v0.1.N` release that carries no host
  binary (`d08de76`).

The host developer does the container recreate and the Mac build.

## 8. Mac builds

Default is the owner's Mac through the bridge, and he installs builds himself. GitHub's macOS runners
are the **fallback** — they bill at ten times the Linux rate and run only by `workflow_dispatch`. Ask
the host developer; it drives the Mac.

---

## Priorities, and what `HANDOVER.md` does not say

1. **First job: the four pre-existing Rust reds.** None of them are yours — all four reproduce on
   base `f7e6e91`, verified:

   | Test | What is actually wrong |
   |---|---|
   | `harness_turn::a_second_turn_reuses_the_warm_child_and_the_live_session` | asserts `prompt_bytes < 200`; the real value is 318 because session entries ride along. The reuse is correct, the assertion is stale |
   | `cli::boot_says_no_token_is_required_when_the_engine_asks_for_none` | pre-existing on base |
   | `cli::boot_states_that_an_unanswered_probe_keeps_requiring_the_token` | pre-existing on base |
   | `blocks::the_catalogue_the_pre_check_and_the_recipes_are_served` | pre-existing on base |

   Do not hunt for a regression in your own tree for these; prove a red against the base commit first.

2. **The client claims a dead stream that is alive.** The events route writes a keepalive comment
   every 5 s, and apps still log "carried no bytes for 30 s — no heartbeat either". The host is right
   and the app's liveness monitor is wrong. Do not "fix" the events route for it; verify by opening
   the stream yourself first:
   `timeout 16 curl -sN -H "Authorization: Bearer $(cat /data/local.token)" http://127.0.0.1:8788/v1/bots/<bot>/events`.

3. **Facts not to re-derive.**
   - The live container is `dune-live`, running the `full` image.
   - Downloads live in `macblizzard/dunebot-releases`, **never** in the source repo: publishing there
     produces a release no app's updater can see, and that mistake has been made once.
   - The Sparkle key that signs the appcast is host-side only; without it the publish stops by design.
   - GitHub's release CDN answers 404/504 for a freshly uploaded asset for up to a minute. Retry before
     concluding the upload failed.

4. **A send that bounces with "already answering a turn" was never queued.** The owner never saw the
   message. Say it plainly and pick the work up in the next turn — this exact confusion cost an
   evening, and a bot that guesses wrong here looks like it ignored him.
