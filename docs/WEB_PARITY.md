# Web parity: same conversations, same face

The web app (`duned`'s `/app`) was built as a second client with its own design language and — more
importantly — **its own conversation log**. Two screenshots of the same bot at the same moment showed
two different chats, and the layout, colours, composer and message rendering all differ from the Mac
app. This is the plan to close both, in the order that matters.

## Browser acceptance pass

Run this checklist before calling a web UI change done. Record the browser/version, viewport, and
result in the pull request; source-string tests do not count as a browser pass.

| Browser | Desktop | Narrow/mobile | Keyboard | Screen reader spot check |
|---|---|---|---|---|
| Safari (macOS and iOS) | sign-in, roster, composer, transcript, settings | roster navigation, theme picker, composer | tab order, visible focus, submit and menus | VoiceOver labels and announcements |
| Chrome | same flows | same flows | same checks | one roster and approval flow |
| Edge | same flows | same flows | same checks | one roster and approval flow |
| Firefox | same flows | same flows | same checks | one roster and approval flow |

Include at least 1280×800 desktop and 390×844 mobile viewports. Check all eight palettes for code,
quote, and status contrast; test an unavailable host and a slow/failed request; verify focus returns
after menus and dialogs close. For voice features, separately record whether microphone permission,
speech recognition, and speech voices are supported by that browser.

## Why the conversations differed (a correctness bug, not a design choice)

* The native apps read the host's harness transcript: `GET /v1/bots/{bot}/messages`, the same rows
  the app streams and the same ones a turn writes.
* The web app used to read `$DUNE_HOME/web/conversations/<bot>.jsonl` — a file only it wrote. A
  message sent in the browser was invisible to the Mac app and to the phone, and the reverse.

**Phase 0 fixed that**, and the paragraph that used to sit here as a known gap is gone with it: the
page now reads and writes `harness_messages` through the same reader and the same writer a turn uses,
so one bot has one conversation. What follows describes what shipped.

## Why it looks different

The web page is Rust-rendered HTML (`duned/src/web/mod.rs`), with `app.css` and the same tokens the
apps draw with. The Mac app is SwiftUI sharing `Sources/DuneUI` components. Nothing forced the two
to agree, and for a while they did not: text-only sidebar rows with no avatars or previews, a
`MODEL` row with a **Use** button instead of a model pill, an orange send button, a bubble around
every answer, no message action row, no long-message collapse, and a different brand header.
Phases 1–2 fixed the tokens and the shell; Phases 3–4 (below) made the composer and the transcript
the Mac's, and `/app/settings` now lists the apps' panes one for one.

## The plan

### Phase 0 — one conversation (correctness, ships first) — **done**

What shipped, and what a reader can check:

1. **One reader.** The conversation page (`conversation()` in `duned/src/web/mod.rs`) pages
   `Store::harness_page` — the reader `GET /v1/bots/{bot}/messages` calls — and `?before=<id>` carries
   the transcript's own id, the same `cursor` that route returns. The page's event stream is still
   per-turn SSE; the *record* it describes is the transcript.
2. **One writer.** `web::turn::Registry::start` writes the owner's row and opens the answer's row with
   `Store::append_harness_message_to` before it spawns the child, and finishes that row with
   `finish_harness_message` (or removes it when the turn said nothing). So a message sent in a browser
   is a message the Mac app and the phone can page, and a failure stays the `error` event it is on the
   apps' path rather than a row in the transcript.
3. **`web/store.rs` keeps no messages.** `Message`, `Page` and the `Transcript` type are gone; what is
   left is the attachment shelf, the `marks.jsonl` labels a browser-sent message carried, and a reader
   for the legacy log. The guard `no_message_writer_lives_here` reads this file's own source and fails
   if a message writer reappears.
4. **One-time import.** `web::migrate::import_once` runs on the first render of a bot's page: every
   row of `web/conversations/<bot>.jsonl` becomes a transcript row, in the browser's own order and with
   the role it was written with, through the turn writer. The file is renamed `<bot>.jsonl.imported`
   **before** the first row is written, which is what makes a re-run import nothing; an empty,
   unreadable or absent file imports nothing and logs one line. A `Stalled` rename writes nothing at
   all — a duplicated transcript is worse than a file still waiting.
5. **Acceptance.** `the_conversation_page_draws_the_rows_the_app_route_serves` (the page's rows are
   the harness reader's rows, in order) and `a_legacy_log_is_imported_once_and_then_shown_on_both_screens`
   (import once, show once, `.jsonl` gone, `.imported` kept) in `duned/src/web/tests.rs`;
   `Tests/test_web_one_conversation.py` pins the doc sentence, the reader, the writer, and the absence
   of a second message store.

Everything below Phase 0 is unchanged by it: the same history is what makes the visual comparison
meaningful.

### Phase 1 — one set of tokens — **done**

What shipped, and what a reader can check:

1. **One declaration site.** `Tools/release/web_tokens.py` prints the `:root` block `app.css`
   carries, and `--check` validates the copy. It reads the palette from `docs/brand/tokens.css` and
   the three ramps `docs/brand/icon.svg` is painted with (`sky`, `sand`, `sun`), and every radius,
   type size and shell dimension from `Tokens.swift` / `Components.swift`. No hex, radius or size is
   typed twice: a value that is not in one of those files cannot be a web token.
2. **The copy is checked, not generated.** `app.css` holds the block so a change is visible in a
   diff; `Tests/test_web_tokens.py` fails when the copy and the sources disagree, when a colour in
   the stylesheet is outside the palette (including an `rgba()` whose RGB is not a brand colour),
   when a token is renumbered in Swift, or when the shell names a length directly instead of a
   token.
3. **The palette is the brand's**, not the previous orange-on-black: `sky #101528 / #0B1020 /
   #080B14` for the field and its raised rail, sand `#F2D9AE / #E3B77F / #C98B52`, ember `#E07A3F`,
   sun `#FFE3B8 / #F0B06A`. A filled control is a sand pill with night ink, which is the mark's own
   skin — the send button is no longer ember. *(Superseded by **The eight themes** below: the page's
   chrome is a palette's, and the brand's colours are the artwork's.)*
4. **`--db-quiet` is the ramp's deep sand (`#C98B52`), not the guide's `sandDeep` (`#B87A44`)**: 6.6:1
   on night against 5.3:1, for a 12 px label. Both are palette values; the deeper one is legible.

### Phase 2 — the shell — **done**

What shipped, and what a reader can check:

1. **The sidebar is the roster.** Bots are grouped under the host's own categories
   (`web/roster.rs`), read **per request** from `$DUNE_HOME/categories.json` — the same file the apps
   read — so a bot moved in an app is moved here on the next page load. A group with no bots still gets its heading, and
   **Uncategorized** is always last, exactly `BotGrouping.groups`. A host with no categories is one
   heading over everything, and the markup says so (`data-note="no-categories"`).
2. **Each row is four facts**: the bot's face (a dune tile in the colour the apps' identity hash
   gives it, `web/face.rs`), its name, one line of the last thing it said and the clock reading —
   the Mac's row, not a text-only list with a bullet. The selected row gets the wash and the hairline
   the Mac fills it with.
3. **The floor is three controls**: Settings (which reaches a page), Search and the panel's toggle
   (drawn disabled, each with a title saying the web app has no search or collapse yet). Requests,
   Providers and All bots stay one click away under a **Host** heading in the list; signing out moved
   to Settings, where a session's end belongs.
4. **The header is the bot pill**: a face and a name in a capsule over the transcript, with the
   harness as its tooltip — not a bare title beside a provider chip.
5. **Acceptance.** `the_sidebar_groups_bots_by_the_hosts_own_categories` (order, counts, and a move
   read without a restart), `a_host_with_no_categories_is_one_group_and_says_so`,
   `a_sidebar_row_carries_the_face_the_name_the_preview_and_the_time`,
   `the_floor_is_the_macs_three_controls` and `the_chat_header_is_the_bot_pill` in
   `duned/src/web/tests.rs`; `Tests/test_web_shell.py` for the checklist of Mac elements, the
   one-grouping rule and the face palette/hash parity.

### Phase 3 — the composer — **done**

What shipped, and what a reader can check:

1. **One row, one card.** `composer_markup` (`duned/src/web/mod.rs`) draws attach, the model pill,
   the field, the gauge and the send arrow inside one `.composer-row`, at `Geometry.composerHeight`
   (52 px), with the Mac's 26 px `radiusComposer` and its 6/8/8 card padding. The field is set in
   `chatBodyMacOS` on `chatLineMacOS` (15/22) and stops at `composerTextMaxHeight` (100 px), then
   scrolls inside itself.
2. **The model is the pill.** The pill carries the current model — `provider/model` from the
   catalogue, the driver's name when the host pins nothing — with the chip glyph and a chevron. The
   pill is the visible choice; the `<select>` inside its disclosure is the control, and `Use`
   submits the unchanged `/app/bots/{bot}/model` post. Two plain forms share the row because HTML
   forbids nesting them: the composer form owns the field and the arrow, the model form owns the
   select and `Use`, and both post normally under the CSP (no inline script).
3. **The counter is inside the composer, at the right.** `used/window` — the newest turn's
   occupancy of the model's own window, `0/1M` before a turn, never the session total and never a
   `+N` tail; the totals stay in the tooltip. The stream moves the numerator with the frame's own
   numbers.
4. **Enter sends, Shift+Enter breaks the line.** The page's one script (`assets.rs`) keeps the
   contract, so a send clears the field and the row stays where it is while the transcript scrolls.
5. **Acceptance.** `the_composer_row_is_attach_pill_field_gauge_and_send`,
   `the_pill_carries_the_current_model_and_the_model_form_still_posts`,
   `the_counter_inside_the_composer_is_used_of_window` in `duned/src/web/tests.rs`, and
   `Tests/test_web_composer.py` for the row, the pill, the keyboard, the gauge and the card metrics.

### Phase 4 — the conversation — **done**

What shipped, and what a reader can check:

1. **No assistant bubble.** The answer is the page's text on the reading column; only the owner's
   message is a bubble, right-aligned, in `radiusBubble`. Both carry the same head line and the same
   type ramp.
2. **An action row that is real.** Every message carries React (the apps' six, posted to the host's
   own reaction route), Read aloud (the browser's `speechSynthesis`, drawn only where it exists),
   Copy (clipboard API, with the platform's own command as the fallback) and Reply (a quoted line
   back in the composer). Phase 4b below has the details.
3. **The long-message fold.** Past the Mac's own clamp — fifty lines, four thousand characters or
   forty inline-code spans, `TranscriptClamp`'s numbers — the row draws its preview and
   `Show full message · N more lines`, then `Show less`. It is a `<details>`, so it opens with the
   page's script refused; the stored text is never truncated.
4. **Tones are palette steps.** Every block tone (`blocks.js`) is a `var(--db-…)` from the palette:
   the layer slabs, the callouts, the badges and the chips.
5. **Acceptance.** `an_assistant_row_is_full_width_and_the_owner_speaks_in_a_bubble`,
   `a_long_body_is_clamped_behind_the_macs_affordance` in `duned/src/web/tests.rs`;
   `Tests/test_web_composer.py` for the action row, the fold's wording and the block tones.

### Phase 4b — markdown, reactions, read-aloud — **done**

The last three honest differences from the Mac — the page drew a reply as pre-wrapped text, offered
no reaction, and had no voice — are closed:

1. **Markdown, rendered on the host.** `duned/src/web/markdown.rs` parses the apps' subset —
   paragraphs, `#`-headings, `-`/`*` bullets, `1.` items, `> ` quotes, `---`/`***` rules, fenced code
   with its language, GitHub pipe tables — and the apps' inline runs: `**bold**`, `*italic*`,
   `` `code` ``, `~~struck~~`, `[label](url)`, `<https://…>` and a bare URL in prose. It is a
   hand-written parser, not a new crate; nothing was added to `Cargo.lock`. **Escaping is the
   structure**: every value goes through `maud`'s text interpolation first, so a `<script>` in a
   reply is drawn as its characters, and the only `PreEscaped` in the module is the copy glyph. A
   link is only an `<a href>` for `http`, `https` or `mailto` — `javascript:` and `data:` stay text.
   Fenced code draws the Mac's inset card — language, `streaming` while the fence is open, a Copy
   button that reads its own `<code>` node — in palette roles (`--db-surface`,
   `--db-border-strong`, `--db-text-secondary`), so it is legible in all eight themes. A clamped
   body folds as before: the preview and the drawer's full body are both rendered markdown.
2. **Reactions, on the host's own store.** Each message carries the apps' six reactions
   (`ReactionEmoji.basic`, names included) in a `<details>` picker that opens with the script
   refused; the buttons are a plain form post to `POST /app/bots/{bot}/react`, which validates with
   `reactions::plan_put` (the same rule `PUT /v1/reactions` applies), writes through
   `reactions::Registry`, and publishes the same `reaction.updated` frame the apps apply. The
   reaction already on a message is the Mac's chip under the words, and pressing it posts the empty
   emoji that clears it. No reaction is offered that the registry would not accept.
3. **Read aloud and dictation, on the browser's own APIs.** `speechSynthesis` reads the row's
   `data-text` — the stored words, which is exactly what the Mac's SpeechReader is given — and the
   one button becomes Stop while it speaks. `SpeechRecognition` / `webkitSpeechRecognition` dictates
   into the composer at the caret and dispatches `input` so the field grows; Enter still sends and a
   heard line is never a submit. Both controls are rendered `hidden` and are revealed only by the
   script that found the API, so a browser without one shows neither rather than a dead control.
4. **Acceptance.** `a_message_is_rendered_as_markdown_and_never_as_markup`,
   `the_clamp_renders_both_halves_and_the_drawer_still_works` and
   `a_reaction_is_drawn_and_removable_and_the_picker_offers_the_six` in `duned/src/web/tests.rs`;
   the markdown module's own `escaping_comes_first`, `only_openable_schemes_become_links`,
   `an_unclosed_fence_is_a_code_block_marked_streaming` and `a_pipe_table_is_a_table` in
   `markdown.rs`; `the_script_wires_speech_only_when_the_browser_has_it` in `assets.rs`;
   `Tests/test_web_messages.py` for the reaction set against `QuickReactionRow.swift`, the
   words-not-markup rule, and the voice controls being gated on the API.
5. **What a browser must still confirm — and which were not tried.** None of this ran in a real
   browser here: this host has no graphical browser, so the guards prove the markup, the script's
   shape and the reaction set, not a painted page. Read aloud's voice list, dictation's microphone
   prompt, the picker's position on a narrow window, and the code card's contrast are things only a
   person at a browser can judge. **Not tested at all:** Safari on macOS and iOS, Chrome, Edge and
   Firefox. Dictation is Chromium-only in practice (`SpeechRecognition` is not in Firefox, and
   Safari's `webkitSpeechRecognition` sends audio to Apple's service); read aloud exists in all of
   them but voices differ per OS. A test pass in any of those browsers is the remaining evidence.

## Settings — the apps' panes, one for one — **done**

`/app/settings` (`duned/src/web/setup.rs`) lists every pane the Mac's window has — Chat, Bots,
Approvals, Providers, Integrations, Computer, Connection, Vault, Appearance, Notifications, Caching,
Shortcuts, About — under the Mac's own groups, plus the bot-level settings the apps keep in the bot
panel (bot defaults/persona/soul/memory, categories, routines, skills, MCP). A row either opens the
page that performs it (`/app/bots`, `/app/providers`, `/app/cards`), performs it in place (Host name,
Connection, **Appearance**), or is drawn disabled with the reason in its title. `Tests/test_web_settings.py` reads the pane list out of
`Apps/DuneMac/Views/MacSettingsView.swift`, so a new pane in the app fails the web test until it is
named here.

## The eight themes — **done**

The apps ship eight palettes and Midnight is the default. The web page used to wear one — the brand's
sand-on-navy — which the owner called out: *"the webapp is still far from looking like the desktop
app… I would need all the exact same themes on the webapp as well, just like the desktop and iOS
apps."* It now ships the same eight, from the same source.

1. **One catalogue, read from the app.** `Tools/release/web_tokens.py` reads
   `Sources/DuneUI/Theme.swift`: the list and its order from `ThemeCatalog.all`, the default from
   `ThemeCatalog.defaultID`, each palette's dozen numbers from its `ThemePalette.make(...)` call. Every
   other role a palette exposes is **derived here by the same arithmetic `make` performs** —
   `controlActive` as the raised surface mixed 6 % toward the text, `textSecondary` 22 % toward the
   canvas, the placeholder 35 % toward the canvas on a light page and toward the text on a dark one, a
   dark palette's hairline a white veil at `borderAlpha × 0.75` — so neither a hex nor a derived hex is
   typed in either file. The soft washes are `Tokens.swift`'s own `accentSoft` / `successSoft` /
   `warningSoft` / `dangerSoft` alphas over the palette's accent, success, warning and danger.
2. **Eight blocks, one selector each.** `app.css` carries `:root` (radius, type, geometry, motion — no
   colour) and one block per palette: `html, [data-theme="midnight"]` for the default, then
   `[data-theme="graphite"]`, `[data-theme="parchment"]`, `[data-theme="gruvbox"]`,
   `[data-theme="tokyo-night"]`, `[data-theme="catppuccin"]`, `[data-theme="dracula"]`,
   `[data-theme="nord"]`. The default block is written on **`html`**, so a page with no attribute is
   Midnight before a line of script runs.
3. **The choice is device-local, like the apps'.** The apps write `dunebot.theme` to `UserDefaults`
   (`ThemeRuntime.defaultsKey`); the web's equivalent is a cookie of the same name, read on every
   request by `duned/src/web/theme.rs` and written onto `<html data-theme="…">`. Settings →
   **Appearance** lists the same eight names in the same order, and `POST /app/settings/theme` writes
   the cookie and nothing else — no host record, no account — so two browsers on one host can differ,
   exactly as two devices can. A cookie naming a palette this build does not publish wears Midnight,
   which is what `ThemeCatalog.theme(id:)` does with an unknown id.
4. **The chrome is a theme; the brand is artwork.** Every rule in `app.css` reads a role
   (`--db-canvas`, `--db-surface`, `--db-accent`, `--db-border`, …) and no literal colour survives
   anywhere in the file. The brand's `night`, sand and ember stay where the apps keep them: the mark,
   the boot artwork, the eyes. Block cards follow too — `blocks.js` reads the same custom properties
   at draw time instead of a hardcoded sand list, so a chart is legible on Parchment as on Midnight.
5. **Acceptance.** `Tests/test_web_themes.py` pins the list, the order, the names and the light flag
   against `Theme.swift` **and** against `duned/src/web/theme.rs`, and re-derives every value of every
   palette from `ThemePalette.make`'s arithmetic — a second implementation, not a call into the
   emitter. `Tests/test_web_tokens.py` checks all eight blocks, the default on `html`, that no colour
   in `app.css` is outside the palettes, that every surface reads a role, that no `var()` is read
   without a declaration, and that `--check` passes *and* fails on a drifted token, a drifted palette,
   a missing palette and an undeclared read. `web/theme.rs`'s unit tests pin the eight ids and the
   fallback; `a_page_wears_midnight_until_the_browser_chose_another`,
   `the_appearance_card_lists_the_apps_eight_and_records_the_choice_on_this_browser` and
   `a_palette_this_build_does_not_ship_changes_nothing` in `duned/src/web/tests.rs` drive it through
   the router.

**What this deliberately changes.** Phase 1's claim that the web page's palette *is* the brand's is
retired: the page is the app's chrome, and the app's chrome is a theme. `Tests/test_boot_surface.py`
was narrowed to the part that is still true — the mark keeps `night` as its field — and says why in
its docstring.

## The four navigation controls — **done**

Four things the Mac's shell could do that the web's could not. Each is a contract with the app, and
each has a guard rather than a claim.

1. **The bot panel.** The Mac's pill opens `MacBotPanel`; the web pill is now a link to
   `/app/bots/{bot}/panel` (`duned/src/web/panel.rs`). The page draws the Mac's bot rows — Computer,
   Library, Model, Notes, Soul/persona, Memory, Skills, MCP, Routines, Category and Delete — in the
   Mac's order. A row that writes calls the **same handler** the JSON route calls (a one-use ticket
   minted for that call: `PUT …/instructions`, `PUT …/memory/{name}`, `PUT …/notes`,
   `PATCH …/skills/{name}`, `PATCH|DELETE …/mcp-servers/{name}`, `PUT …/category`), so the page cannot
   accept what the apps would refuse. Computer and Library open pages of their own
   (`/app/bots/{bot}/computer`, `/app/bots/{bot}/library`); routines are listed read-only; delete
   keeps its two-step confirm page.
2. **Search.** The floor's search is a link to `GET /app/search?q=`, not a disabled button. The page
   reads the host's own message store through `Store::search_harness` (current conversations only,
   `LIKE` over `harness_messages`), groups hits by bot, draws the matched line with `<mark>` and links
   into that conversation. Empty, short and no-results states each say which they are.
3. **Rail folding.** The toggle posts to `/app/rail` and writes `dunebot.rail` — a cookie, the
   device-local equivalent of the Mac's sidebar preference. The folded rail draws faces and drops
   the text nodes (`row-name`, previews, headings, pin controls); the toggle's `aria-expanded` and
   title say which state it is in, and `--sidebar-compact` (from `Tokens.swift`) is the width.
4. **Pinned chats.** A pin posts to `/app/pins` and writes `dunebot.pins`, the cookie twin of the
   Mac's `dunebot.pinnedBots.<host>`. Every row carries a pin press (`aria-pressed`), the roster
   grows a **Pinned** heading above the categories (`BotGrouping.pinnedName`), and the order inside
   every group is the **one** `roster::order_rows` — pinned first, then newest, then name.

**Acceptance.** `Tests/test_web_nav.py` pins the pill→route link, the Mac's row list read out of
`MacBotPanel.swift`, the six writing forms and the read-only rows, the search link/route/reader and
its three states, the fold cookie and the text-free collapsed markup, and the single pinned-first
ordering function. `duned/src/web/tests.rs` drives all four through the router:
`the_bot_pill_opens_a_panel_with_the_macs_rows`,
`each_panel_row_writes_through_the_hosts_own_route`,
`search_reads_every_bots_conversation_and_says_what_it_found`,
`the_rail_folds_to_faces_and_the_cookie_remembers_it`, and
`pinned_bots_come_first_and_the_pin_is_this_browsers`.

## Metrics, not just the palette

The web page draws with the Mac's measurements, not only its colours: `Tools/release/web_tokens.py`
emits `radiusComposer`, `radiusPicker`, `composerHeight`, `composerButton`, `composerTextMaxHeight`
and `chatBodyMacOS` alongside the shell's tokens and the eight palettes, and `app.css` uses them
for the composer card, the control circles, the field's ceiling and the transcript's type. Where a
SwiftUI modifier cannot be copied — the glass, the hover lift, the press scale — the measured result
(height, padding, radius, weight, colour role) is what is matched.

### Phase 5 — a guard that stays honest

A parity checklist test enumerating each shell component and the CSS class that must exist for it, so
a new Mac control cannot ship without its web twin being at least named. Each release: two
screenshots (Mac, web) of the same bot, side by side, before the build is published.

## Order of work, and why

Phase 0 first because a shared history makes every later comparison meaningful — you cannot judge two
layouts while they show two different chats. Tokens (1) before components (2–4) because it stops the
palette diverging again mid-work. Phase 5 last but before the next release, so this gap cannot reopen
quietly.
