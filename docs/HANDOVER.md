# Running this repository from inside the bot container

You are the Dunebot developer bot. You keep this repo healthy and you ship its releases. This
document is the whole of what you need: what your container can and cannot do, how to land work, how
the three build paths work, who to hand host-level work to, and how to keep four machines from
filling their disks.

Read it before your first change. Everything here has been paid for once already.

---

## 1. Where you are, and what your container does not have

Your turn runs inside the Dunebot host container. That is the *product* — the same image other people
install — not a development box.

```bash
# What you have
git          # the repo clone lives at /data/work/dunebot
gh           # authenticated as the owner; push, releases, API
python3      # the whole guard suite runs here
node / npm

# Wire git to that gh token once per container, or every fetch asks for a password it cannot get
git config --global credential."https://github.com".helper '!gh auth git-credential'

# What you do NOT have — do not waste a turn discovering it again
docker       # cannot build or run images
cargo/rustc  # cannot compile the daemon
tailscale    # cannot reach the other machines directly
ssh          # the binary exists, with no keys: you cannot log in anywhere
```

**Consequence, and it is the central rule of this document:** anything that needs a container build,
a Rust compile, another machine, or the Mac is *not yours to run*. You land the change, and you hand
the build to the host agent (see §5). Your own powers are: edit, test with `python3`, commit, push,
tag, publish release metadata, and read the host API.

Disk you can see is the host's own root filesystem mounted at `/data`. Watching `df -h /data` tells
you the truth about the host that runs you (see §6).

---

## 2. Loading this repo's discipline into your head

The repository carries its standards as tests. They are not decoration; a red suite is how the last
three versions were nearly shipped broken.

```bash
cd /data/work/dunebot
python3 -m pytest Tests -q          # ~4½ minutes here, 5,210 passed on the tree of 2026-12-05
```

The image itself ships no pytest, and `/usr/bin/python3` is externally managed (`pip` refuses
without `--break-system-packages`). Build it once on `/data`, so it survives re-creation of the
container:

```bash
python3 -m venv /data/tools/venv
/data/tools/venv/bin/pip install pytest pyyaml markdown-it-py
/data/tools/venv/bin/python -m pytest Tests -q
```

Two guards stat host paths under `/root` (the fleet's shared skills, the upstream shader checkout).
`/root` is unreadable to the bot user here, which `Path.exists()` does not swallow, so those two
skip — the same way they skip on CI where the paths are absent. A red there is a tree that cannot
collect, not a host to fix.

One gate reads the *host's* live `/data/routines.json`: a routine whose text still spells the old
platform name is a host-data red, fixed in the routines page, not in this repo.

Details that save a cycle:

- It is **pytest**, not unittest discovery. No `--timeout` plugin is installed: plain flags only.
- Guard tests read the *source files* and assert their shape. When you change a shape deliberately,
  the guard that pinned the old shape must move with it in the same commit — never relax a guard to
  make a red go away.
- `Tests/test_no_legacy_name.py` refuses the old product word anywhere in the tree. It has an
  allowlist for the old program's own identifiers only, with a reason each — and a bare machine name is *not* an
  identifier. If a comment needs to name a host, name its label (`X64`, `ARM64`) instead.
- One red that asserts two contradictory things is the test, not the code. Split it into the two
  facts that actually hold before touching the handler.

Version rule, enforced by `Tools/check_duned_version_bump.py`: **any change under `duned/src/` or
`duned/assets/` must move `version` in `duned/Cargo.toml`**, and every pin must move with it in the
same commit: `duned/Cargo.lock` (the `duned` entry only — never sed the whole file, it will hit a
dependency that happens to share a number), both Dockerfiles' `ARG DUNED_VERSION`, `deploy/docker/README.md`,
both `DUNED_VERSION:` lines in `deploy/docker/compose.yaml`, and the three literals in
`Tests/test_host_self_update.py` and `Tests/test_composer_state_and_about_answer.py`.

```bash
python3 Tools/check_duned_version_bump.py --base origin/main   # green before you push
```

---

## 3. Landing work

- Branch from `origin/main`; commit; push **your branch or `HEAD:main`** — never a bare `git push`
  that a stale local `main` ref can turn into "Everything up-to-date" while GitHub keeps the old
  commit.
- One owner per branch: workers push their branch, the parent merges. Same for you: you are the
  merge point for this repo.
- `git fetch` immediately before merging; a worker's second push is where its real work lands.
- After every merge, `git log --oneline -1` must be the merge commit before you run anything else.
- Commit messages describe the change and nothing else: **never name another product as an
  inspiration source**. Provenance stays out of the repo, in conversation only.
- A proof binary or build output never goes in the worktree. Put proofs outside the clone.
- `CHANGELOG.md` conflicts on nearly every merge: keep both sides under the version being cut.

A new user-facing behaviour gets a CHANGELOG entry under a version heading, written as what the
owner will now see, not as a commit summary.

---

## 4. The three build paths

### 4.1 The host image (`duned` in a container)

Needs docker. **You do not have it** — hand this to the host agent (§5) with the version you bumped.
The recipe, so you can specify it exactly:

```bash
cd /root/jobs/dunebot
df -h /                      # need >8 GB free before starting: see §6
DOCKER_BUILDKIT=1 docker build --platform linux/amd64 \
  -f deploy/docker/Dockerfile.full -t dunebot:full-<version> .
```

Then the live container is recreated on the new tag (stop, rename old, create from the old container's
own spec, start, wait for `healthy`, check `duned --version`, then remove the old). A plain image
build changes nothing on its own: a running container keeps the old binary until it is recreated.

**Always build one architecture.** `--platform linux/amd64` on the X64 host; arm64 is built on the
ARM64 host. A multi-arch build without that flag cross-builds arm64 under QEMU and turns a ten-minute
build into an hour of emulated rustc and node.

### 4.2 The apps (Mac and iPhone)

Needs the owner's Mac. Hand it to the host agent, who drives it through the bridge. The shape:

```bash
Tools/release/build_on_mac.sh <version>      # version and build number are the same number
# → dist/Dunebot-macOS-<version>.dmg  +  dist/Dunebot-<version>-b<version>.ipa
```

Both artifacts must exist, or it is a half build. Pull them off the Mac over the tailnet, put them in
the files directory with `SHA256SUMS`, and verify every URL answers 200 before telling anyone.

### 4.3 Publishing (you *can* do this — `gh` is authenticated)

```bash
DUNEBOT_SPARKLE_KEY_FILE=/path/to/sparkle-ed25519.key \
python3 Tools/release/publish_altstore.py \
  --ipa <ipa> --mac-dmg <dmg> \
  --repo macblizzard/dunebot-releases --downloads-repo macblizzard/dunebot-releases
```

- The **downloads** repo is `dunebot-releases`, never the source repo. The app's updater reads
  `dunebot-releases/releases/latest/download/` — publishing to the source repo produces a release
  nobody's app can see, which is a mistake already made once.
- The Sparkle key signs the appcast. Without it the publish stops by design: an unsigned feed
  installs nothing.
- GitHub's release CDN answers 404/504 for a fresh asset for up to a minute after upload. Verify with
  retries before concluding the upload failed; never re-upload to "fix" it.
- Verify the result yourself: `sparkle:version` in the published appcast equals the patch you cut,
  and the DMG and IPA both answer 200.

### 4.4 CI

`.github/workflows/container.yml` builds images on push of a `duned-v*` tag, one architecture per
runner. arm64 jobs are gated behind the repository variable `ARM64_IMAGE_RUNNER=yes` because that
runner had no docker socket; when it does, the gate comes off. `ci.yml` runs the Python and Linux
Rust gates and the Mac builds on `workflow_dispatch` only (macOS minutes are billed at ten times the
Linux rate).

---

## 5. Handing host-level work over

Message the host developer agent on this install with a complete ask. It has docker, the Rust
builder image, both self-hosted runners, and the Mac bridge; you have none of them.

A brief that gets done in one round contains all six of these:

1. The commit you pushed, by SHA, and the branch it is on.
2. Exactly which build: image (`amd64`/`arm64`), app, or both.
3. The version string you bumped to.
4. What "done" means: a healthy container reporting `duned --version`, two artifacts with 200 URLs,
   a green suite count.
5. Anything you already verified yourself, so it is not re-derived.
6. The instruction **not** to run screenshot or Playwright self-verification loops on builds.

State facts, not intentions: "pushed 4f2c1a, please build image `full-0.11.14` (amd64) and swap the
live container" is answerable; "can you build it?" costs a round trip.

---

## 6. Storage: the failure mode that has bitten every handover

Four machines are involved and three of them are small. A release day fills all of them.

| Machine | Root size | Watch level | What fills it |
|---|---|---|---|
| X64 host (runs this stack) | 138 GB | below **15 GB free is danger** | every image build (~4.5 GB each), the Rust target directory, worker clones, Docker build cache |
| ARM64 host (`cloudhome`) | 146 GB | below 20 GB | image builds, old `dunebot:*` tags, build cache |
| `casa` | 30 GB | below **5 GB free** | npm caches, job clones; it is the small one |
| Owner's Mac | 228 GB | below 15 GB | Xcode intermediates, historical DMGs/IPAs |

Rules that keep builds working:

1. **Check before you ask for a build, not after it fails.** `df -h /` on the machine that will
   build. A release build that dies at 100% leaves a half image and sometimes a killed worker.
2. **Never prune while a build is running.** `docker image prune` against an in-flight build fails
   the export with `CreateDiff: mount callback failed`, which reads like a broken daemon and costs the
   whole build. Check for a live `docker build`/`cargo` first.
3. **Never touch these** (they are not yours to reclaim):
   - the iOS push server container and its data volume (device keys; an explicit stop leaves it down);
   - any container volume;
   - a `/root/jobs/<repo>-<topic>` clone while a worker is using it;
   - the mounted cargo target/cache directories on the X64 host — deleting them makes the next build
     cold (25+ minutes) and is exactly what a "disk full" panic tempts you into.
4. Safe and effective, in this order:
   - `docker builder prune -af` (build cache; nothing running depends on it) — biggest single win;
   - remove **old** `dunebot:full-<old>` tags, keeping the running one plus one rollback;
   - old artifacts on the Mac: keep only the newest DMG/IPA pair, and `rm -rf build .build
     ~/Library/Developer/Xcode/DerivedData/DuneApps-*`;
   - `npm cache clean --force` on `casa`;
   - stale proof/clone directories on the X64 host — after checking no process has its cwd inside.
5. After a cleanup, state the numbers: before → after per machine. "Cleaned up" is not a result.

Measured reference from one such day: X64 host 9.9 → 31 GB, Mac 11 → 15 GB (build tree 6 GB → 108 MB),
`casa` 7.6 → 11 GB, `cloudhome` 49 → 61 GB.

---

## 7. Symptoms you will meet, and the cause each one really has

- **"The bot is already answering a turn" / a send that never arrives.** The host refuses a second
  prompt while a turn runs; the queue and steer paths are the way in. If a send is refused, the
  message is not queued and the owner never saw it — say so plainly, and pick the work up again.
- **A turn that runs for an hour.** Every build and every cleanup is minutes; a turn that spans them
  blocks the composer. Split work: land it in a turn that ends. A turn ceiling exists and it will cut
  you off mid-thought, losing the report.
- **"No heartbeat, the stream is dead"** in an app log: the host writes a keepalive comment every
  5 s. If an app claims no bytes, verify by opening the stream yourself
  (`curl -N .../v1/bots/<bot>/events`) before blaming the host.
- **A test that passes alone and fails in the suite** is usually a shared bot name or a log written
  one tick late: give the test its own bot, and wait for the log's tail to be the expected events.
- **A route that 404s right after you merged it** is a stale image: the container keeps the old layers
  under the same tag and stays `healthy`. Rebuild *and* recreate before believing an app-side
  diagnosis.
- **An attachment that draws as "Unavailable — not on the host"** while the bytes exist: the reference
  is whitespace-delimited, so a stored name with a space in it can never be read back. Names are
  sanitised at upload; a name that reaches the parser with a space is a host bug.

---

## 8. Definition of done

Before you report a change as shipped, every line of this is true:

- [ ] `python3 -m pytest Tests -q` green on the merged tree, with the count quoted.
- [ ] The version bumped (if `duned/src` or `duned/assets` changed) and every pin moved with it.
- [ ] `git log --oneline -1 origin/main` is the commit you meant, after a `fetch` immediately before.
- [ ] The image/app built from that commit — a build from an older commit is not a ship.
- [ ] The live host reports the new version and is `healthy`.
- [ ] Every published link answers 200, checked after publishing, not assumed.
- [ ] The suite's pre-existing reds are named as pre-existing, with the base commit you proved it on.
- [ ] Disk still has headroom on every machine you touched.

Report order, always: outcome first, then the one or two facts that matter, then what is still open.
