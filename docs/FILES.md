# Files a bot can actually hand you

A bot saves a file on the host and gets back a link. The link downloads the file on the owner's
phone, Mac or browser with no sign-in — the promise the default soul used to make about
`/srv/dunebot-files`, which was never a real directory on a real server.

## Where the bytes live

One store on the data volume, so it survives a restart and a container recreation with the volume:

```
/data/files/<bot>/<YYYY-MM-DD>-<slug>.<ext>
```

`<state>` is `DUNE_HOME` (default `~/.dune`, `/data` in the container). A bot name is one lowercase
path segment. A file name is refused — not cleaned up — if it contains a separator, `..`, a leading
dot or a control character, and the remaining characters are slugified into the stored name. The
date is the UTC day of the save.

Saving the same name twice in one day does **not** overwrite: the second is
`…-2.pdf`, the third `…-3.pdf`. A link already handed over keeps pointing at the bytes it promised.

**The cap is 100 MB per file.** The route is mounted behind a body limit of the cap plus a KiB, and
the handler checks the length again so its own sentence is what answers: *the host stores files up
to 100 MB; this one is 104.2 MB.*

## Routes

| Route | Auth | What it does |
| --- | --- | --- |
| `POST /v1/files/{bot}/{name}` | device bearer (the local token is one) | raw body, the file's content type; answers `{name, size, sha256, url, expires_at}` |
| `GET /v1/files?bot=<bot>` | device bearer | that bot's files newest first; without `bot`, every bot's. Each row has `size`, `created_at`, `content_type` and a freshly signed `url` |
| `DELETE /v1/files/{bot}/{name}` | device bearer | removes the row and the bytes; the old link then answers 404 |
| `GET /files/{bot}/{name}?sig=…&exp=…` | none — the link is the credential | the bytes, as a download |

`POST` and `GET /v1/files` use the same gate as every other `/v1` route (`require_device`):
a session token, a device ticket, or the service's `local.token` that a bot's helper reads.

### The download link

```
GET /files/<bot>/<name>?sig=<64 hex>&exp=<unix seconds>
```

The signature is HMAC-SHA256 over `bot\nname\nexp`, keyed by a per-host key at
`<state>/files/.host-key` — created on first use, mode `0600`, never logged and never returned to a
client. Neither a bot name nor a stored name can contain a newline, so the three fields cannot be
rearranged into the same message.

The default lifetime is **seven days** (`LINK_TTL_SECONDS`). An expired link, a wrong signature, or a
missing one answers `403` with a sentence. A valid link for a file that is gone answers `404`. A path
that is not a bot/name pair this host would ever store answers `400`, and is never joined to a
filesystem path.

The response carries `Content-Disposition: attachment`, the stored content type, `Content-Length`,
`ETag` (the SHA-256, quoted), `Accept-Ranges: bytes` and `Range` support: a single range answers
`206` with `Content-Range`, an unsatisfiable one `416` with `bytes */<total>`. That is what lets a
large video resume on a phone that lost the network.

### The origin comes from the request — unless that origin is loopback

A link is built from the request's own origin: `X-Forwarded-Host` then `Host`, with
`X-Forwarded-Proto` when a trusted proxy set one. A host reached as `dune.tailnet.ts.net` produces
tailnet links, and a request from a browser on the LAN keeps that LAN address.

A bot runs inside the container and calls the API over `127.0.0.1:8788`, so its next request's
origin is the one address that cannot work anywhere else. When the resolved host is loopback
(`127.0.0.1`, any `127.x` address, `localhost`, `::1`, `0.0.0.0`, or the container's own name), the
host uses its **Public address** instead: `DUNED_PUBLIC_URL` when set, otherwise the setting on the
Settings page (stored as the `files.public_url` document).

With neither, the host does **not** invent one. `POST /v1/files` still saves the bytes, and answers
`"url": null` with a `reason` sentence telling the owner to set the public address; `GET /v1/files`
returns the same pair on every row. That refusal is deliberate: the alternative, picking the first
non-loopback interface, can choose a Docker bridge address the owner's phone cannot reach either,
and a confident wrong link is worse than an honest gap. Once the address is set, the next listing
mints the link for the file that is already saved.

The public address must be an `http(s)` base with no path, query or fragment. A loopback address is
refused there too — setting `http://127.0.0.1:8788` as the public address would restore the bug.

## The `file` card in chat

A shared file arrives as a card, not a bare URL. The block catalogue
(`duned/assets/blocks/catalog.json`) has a `file` kind:

```json
{"type": "file", "name": "2026-12-03-report.pdf",
 "url": "https://…/files/mo/2026-12-03-report.pdf?sig=…&exp=…",
 "size": 184320, "mime": "application/pdf", "title": "The printer fix"}
```

`name` and `url` are required; the host accepts `http` as well as `https` for `url` because a LAN
address is a real origin. It is always the origin the host answered with — never one the bot built,
and never `127.0.0.1`. When the host answered no `url`, the skill says so with the host's `reason`
and draws no card. The Mac and iOS block renderers (`BlocksFileView`) and the web renderer
(`duned/assets/web/blocks.js`) draw a file glyph, the name, a human size and a Download
button that opens the link. The card never fetches the bytes itself: the platform's download is the
download, with the host's headers and range support.

## The skill every bot gets

`duned/assets/agent-skills/file-share/SKILL.md`, installed by the same boot and create paths as
every other bundled skill (`skills::install` and `skills::install_for_bot`), with the helper
`duned/assets/agent-skills/bin/share_file` installed at `<state>/bin/share_file` (mode `0755`).

```bash
share_file /path/to/report.pdf     # link on line 1, the `file` block, then the ::card marker
share_file --list                  # this bot's files, newest first
share_file --delete NAME           # remove one; its link stops working
```

The helper reads the host token from the harness environment (`$DUNED_LOCAL_TOKEN`, then
`$DUNED_LOCAL_TOKEN_FILE`, then `local.token` beside the script) and takes the bot name from
`--bot`, `$DUNED_BOT`, or the `bots/<bot>/harness` shape of `$HOME`. It never builds a link: it
prints what the host answered; if the host answers `"url": null`, it prints the host's `reason`
sentence and exits non-zero rather than inventing an address.

The default soul's file bullet points at that skill in one line. It no longer names a directory.

## The apps and the web page

The list lives in each bot's **Library** — the pane every app already opens from the bot — and
nowhere else. Settings has no second list of the same rows.

* **Mac** — the bot panel's Library row (`Apps/DuneMac/Workspace/MacBotPanel.swift`) opens
  `MacWorkspaceSheet`; its **Files <bot> shared with you** section draws
  `Sources/DuneUI/FilesPane.swift`, reading `GET /v1/files?bot=` through
  `AppModel.loadHostFiles(bot:)` — read by the Library's own `load()` when it appears, because the
  section is not drawn at all when the bot has no workspace files. Each row: name, size, date,
  **Copy link**, **Download**, **Delete**; the delete asks first. A row whose host answer carries no
  `url` says *the host answered no link* rather than offering a dead button; a failed read is one
  line and no rows; an empty store is one quiet line.
* **iPhone** — the drawer's Library row opens `Apps/DuneMobile/Views/WorkspaceSheet.swift`, with the
  same section, the same verbs and the same loader on appear. Its empty screen is only shown when
  both halves — the workspace listing and the shared store — answered empty.
* **Both apps, viewing a file** — tapping a row with a link opens `Sources/DuneUI/HostFileViewer.swift`
  over the list, and the Mac draws the same file in its right-hand Library pane: an image is drawn,
  a `.md`/`.markdown` file is formatted Markdown (headings, emphasis, lists, links, code and pipe
  tables, with text selection where the file has no link and links limited to http/https/mailto),
  ordinary text/JSON/CSV/source stays monospaced, a PDF is laid out by PDFKit, and any other kind
  (or one over 24 MB) shows its name, its size, a sentence saying there is no preview, and a
  **Download** button. Download stays on the row as well; the bytes are fetched from the same signed
  link the row opens, so the viewer adds no route and no credential.
* **Web** — `/app/bots/{bot}/library` (`duned/src/web/library.rs`) draws the same rows from
  `GET /v1/files?bot=`, the link minted for that page's own origin, Download/Copy link per row, and
  Delete behind a confirmation page (`/app/files/delete`) that lands back on that Library. A
  harness-home Markdown file is formatted by the host's own safe renderer; a PDF under 24 MB is
  embedded from `/app/bots/{bot}/library/pdf?path=…`, a session-gated route that serves only a
  validated bot-relative `.pdf` whose bytes begin like a PDF, with `application/pdf` and `nosniff`.
  An oversize, malformed or non-PDF file is named instead, and an HTML page renamed `.pdf` is never
  served as one. The old `/app/files` list is gone: the address now redirects to the bot list rather
  than showing a second copy of the same files.

## Guards

* `duned/src/files.rs` — save round-trips through the signed link with the right headers; a wrong
  signature and an expired `exp` are refused; traversal and separators are refused; the cap is
  refused with the cap in the sentence; the same name gets a suffix; `Range` answers `206` with the
  right slice; a fresh state over the same directory still sees the file; listing is per bot;
  delete makes the old link 404; the key file is `0600` and appears in no answer or stored log.
* `duned/src/skills.rs` — a new bot receives the `file-share` skill and its helper is executable.
* `Tests/test_host_files.py` — the soul names the skill, not the dead directory; the routes are
  mounted; the catalogue and every surface draw the `file` card; the Library views call the routes.
* `Tests/test_library_files.py` — both Libraries draw the section for their own bot from
  `GET /v1/files?bot=`; Download, Copy link and the confirmed Delete are on the row; Settings has no
  second list; a failed read is one line and no rows; the web Library lists the files and
  `/app/files` only redirects.
* `Tests/test_library_viewer.py` — the phone reads the store in its own `load()` on appear and only
  says "nothing" when both halves are empty; a row's tap opens `HostFileViewer`; the viewer draws
  images, formatted Markdown, monospaced text and PDFs and has the no-preview branch with Download; a
  failed fetch is one line. `Tests/DuneKitTests/HostFilePreviewTests.swift` pins which names choose
  the Markdown branch, and `duned/src/web/library.rs`'s tests pin the formatted document, the
  injected-`<script>` refusal, and the PDF route's auth, type, size and malformed-bytes refusals.
* `Tests/test_blocks_catalog.py`, `Tests/test_blocks_web.py` — the usual block-catalogue guards,
  now with `file` in the set.
