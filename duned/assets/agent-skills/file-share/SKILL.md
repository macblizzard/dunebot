---
name: file-share
description: Share a file from this host as a link the owner can open.
managed_by: dune-bridge
version: 1.0.0
platforms: [linux, macos, windows]
metadata:
  dune:
    tags: [files, download, share, link]
---

# Files the owner can actually open

A file you produce lives on the host, not in the chat. Save it to the host's store, then hand the
owner the link the host answered — the link works in Safari, Finder or any browser on their phone
and Mac, with no sign-in, and it downloads rather than opening as a page.

## Save it

```bash
@@BIN@@/share_file /path/to/report.pdf
```

The script prints three things, in this order:

```
https://dune.example.ts.net/files/mo/2026-12-03-report.pdf?sig=…&exp=…
{"type":"file","name":"2026-12-03-report.pdf","url":"https://…","size":184320,"mime":"application/pdf"}
::card{id="file-1a2b3c4d5e" kind="blocks" file="cards/file-1a2b3c4d5e.json"}
```

1. **The link, on its own line.** Give it to the owner exactly as printed, on its own line.
2. **The block.** This is the `file` card (see the `agent-blocks` skill): name, size and a Download
   button. The script has already written it to `cards/…json` in your home.
3. **The marker.** Put this line in your reply, alone on a line. That is what makes the file arrive
   as a card in the chat instead of a bare URL.

```bash
@@BIN@@/share_file --list          # this bot's files, newest first
@@BIN@@/share_file --delete NAME   # remove one; its old link stops working
```

The host token is the one the harness already gives you (`$DUNED_LOCAL_TOKEN`, or the token file
`@@TOKEN_FILE@@`). Never put a token in a file or a message.

## When the host answers no link

The host saves the file but answers `"url": null` and a `reason` sentence when it has no public
address set — that is, when your request reached it over `127.0.0.1` and the owner has not told the
host which address their phone uses. The script prints that sentence and exits non-zero.

Say the sentence to the owner, in your own words if you like, but say the same thing: the file is
saved, there is no usable link yet, and they can set **Public address** under Settings (or
`DUNED_PUBLIC_URL` on the host) and then ask you to list the files. Do **not** print a card in this
case: the `file` card requires the URL the host answered, and there is none. Do not build one from
`127.0.0.1`, the container's name, or a path you assume — that link opens only on the host itself,
which is exactly what went wrong before.

## The rules

- **Never invent a link.** If the script fails or the host answers no `url`, say that plainly and do
  not hand over a guessed address. A link is a promise the file is there.
- **Never write a link yourself** from a path you assume. The host signs each link; only its answer
  is a link.
- **The cap is 100 MB per file.** A bigger file is refused, with the cap in the sentence. Do not
  split it silently — tell the owner it is too big for the store.
- **A link lasts seven days.** If the owner comes back later, run `--list` and hand a fresh one.
- **One card, then the sentence.** Say what the file is in one line; the card carries the name,
  size and Download. Do not also paste the URL in prose as well as the card, unless the surface
  cannot draw a card.
- The file stays on the host until it is deleted. Deleting is how a link stops working.
