# The pane text sweep

The owner, looking at Settings: *"we have a lot of comments like that throughout the apps, which
really doesn't help much — can we remove all the unhelpful comments inside the apps and make the
apps all clean."* He meant the **sentences on screen**: the ambient notes under rows and headings
that explain how the host is built, why a thing is the way it is, what a mask is, or what the app is
about to do — not code comments.

This file is the inventory taken before anything was deleted. One row per user-visible string that
was a candidate, with the decision and a three- or four-word reason. The deletions follow exactly
the `remove` rows.

## The rule, as applied

- **Remove** ambient explanation: how the host is built, why a thing is the way it is, what a mask
  is, what the app is about to do, a restatement of the row above it, and any paragraph longer than
  one short line that is not an outcome.
- **Keep** what a person needs to act or to understand a failure: a host's error or refusal, a
  destructive warning, a one-line status ("Saved", "Update failed: …"), a field's label or
  placeholder, and anything naming a concrete next step.
- **Keep** every accessibility label and hint exactly as it is — they are read aloud, not decoration.
- **Keep** a note that is the only record of a decision the owner asked for by name (the defaults-box
  provenance line, "built into this host — edit it and Save to make it yours").
- A string that reads like an error or a refusal is out of scope even when it is long: that is the
  app telling the owner what the host said.

## Summary

| Decision | Count |
| --- | --- |
| remove | 133 |
| keep | 110 |

---

## Apps/DuneMac — Settings window

### `Views/ProvidersSettingsTab.swift` (Harness logins)

| String | Decision | Reason |
| --- | --- | --- |
| "This host did not say how this harness takes a login." | remove | host-silence filler |
| "This harness reads its own config file, so there is no login to give it from here. Configure it with its own CLI on the host." | remove | row explains itself |
| "One login per harness for this whole host — the single `opencode` account every bot uses. A key is written owner-only where the CLI reads it and never shown again: this list only ever has the host's mask." | remove | footer essay on host |
| host `lines` under each harness name | remove | ambient host detail |
| "Every bot that runs {harness} on this host uses this one login." | remove | restates the table |
| "This host already holds a ChatGPT login … picks it up on its next turn." | remove | explanation, not outcome |
| "Every bot that runs {harness} uses it from its next turn." | remove | restates the row |
| "{harness} reads its own config file, which this app does not write. …not something an app can set." | keep | refusal plus next step |
| "Written owner-only to {path}" | keep | short, concrete fact |
| "Sign in with the account this host's {harness} uses." | keep | names the next step |
| "Open the page below and enter the code. This window will notice when it is done." | keep | next step for the flow |
| "Waiting for you — nothing to press here." | keep | current state |
| "Update available" / "Up to date" / "No image version to compare against" | keep | status words |

### `Views/MacSettingsView.swift` (Chat, Bots, Connection)

| String | Decision | Reason |
| --- | --- | --- |
| "The host compacts a conversation on its own when it nears the model's window. The header still shows how full the context is." | remove | ambient host behaviour |
| "Takes effect the next time you open a bot. Never turns the roll off; the conversation then only gets faster paging, not smaller." | remove | paragraphs about mechanics |
| "Connect a server takes an address and an account, or the password … coming back is a password rather than a typed address." | remove | footer describing verbs |
| "{pairing storage description}" clause inside the Host footer | remove | keychain essay |
| "The session is revoked on the host (the logout route, best effort) … sign in again … to come back." | keep | destructive consequence |
| "Signed in with an account." / "Not signed in. Enter the host's address, a username and a password." | keep | state plus next step |
| "Connect to the host, or check again if it answered with no profiles." | keep | names the next step |
| "The model's thinking, above each answer." (and the other two toggle subtitles) | keep | one line per control |
| `BotChatCeiling.explanation` — "…The old chat moves to Previous conversations, with every message kept." | keep | says nothing is deleted |

### `Views/IntegrationsTab.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "Let your bots read and act in your own accounts. The connection is made on Composio's page — …" | remove | header essay |
| "One project key for this host — it powers the services below (Gmail, Calendar, Drive, …)." | remove | key-card blurb |
| "Lets this host read and manage your tailnet's devices … Stored now; nothing uses it yet." | remove | key-card blurb |
| "Connections are held by Composio, never by this app." | remove | ambient reassurance |
| "The key goes to Composio through this host. It is not kept by the app …" | remove | sheet essay |
| "No Composio key on this host yet — add one above, then press Refresh." | keep | state plus next step |
| "Add a Composio key above first — it is what connects these." | keep | names the next step |
| "This host does not offer {service} yet." | keep | host's refusal |
| "{service} did not accept that key." / "Still not connected — …press Refresh." | keep | outcome plus next step |
| `service.blurb` (the host's own sentence per service) | keep | host's words |

### `Views/LocalComputerSettingsView.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "Local execution runs commands under your macOS account … Commands run only while this switch is on." | remove | footer essay |
| "Dunebot is ad-hoc signed, so macOS may ask again after an app update. …" | remove | footer essay |
| "Every agent on the host gets a mac-local-computer skill … this button only re-runs that." | remove | footer essay |
| "A login item starts the app after a restart … neither of which an app can arrange for itself." | remove | footer essay |
| "Dunebot starts when you log in, so computer use is reachable … This does not wake a sleeping Mac." | remove | essay; see next row |
| "Dunebot starts when you log in." / "Dunebot does not start by itself." | keep | one-line state |
| "Allowed here, but macOS is holding it: turn Dunebot on under System Settings → General → Login Items." | keep | names the next step |
| "macOS did not accept a login item for this build." | keep | host refusal |
| "Sign in to a host first: the instructions are written on the host, not on this Mac." | keep | names the next step |
| "The command line the skill points at is missing on the host." | keep | failure |
| "No bot has its own copy yet: the skill was written, but no bot home could take it." | keep | warning |

### `Views/AboutSettingsTab.swift`, `AppearanceSettingsTab.swift`, `NotificationsSettingsTab.swift`, `CachingSettingsTab.swift`, `ShortcutsSettingsTab.swift`, `ApprovalSettingsTab.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "Checked in the app; the disk image comes from the published feed." | remove | explains mechanism |
| "Colours for the whole app. The same list is in the ⌘K palette." | remove | restates the picker |
| "Breathe, blink, squint and turn. macOS's Reduce Motion is on — …" | remove | ambient description |
| "Breathe, blink, squint and turn. Faces smaller than 18 pt stay still either way." | remove | ambient description |
| "Reduce Motion is on; this switch overrides it." | keep | explains a state |
| "How opaque the window is. Lower values let the desktop show through." | remove | restates the slider |
| "How big a row in the bot list is: … The middle is the size the list shipped with." | remove | restates the slider |
| "A banner and a Dock badge whenever a bot replies … its own transcript has already said it." | remove | behaviour essay |
| "Sideloaded builds have no Apple push credential … Nothing is sent unless a URL is registered here." | remove | first half ambient |
| "Nothing is sent unless a URL is registered here." | keep | privacy fact |
| "A quieted bot still counts on its row and in the badge; it just never raises a banner." | remove | explains the toggle |
| "Press a field, then the combination. Escape cancels; ⌫ clears a row." | keep | how to use the pane |
| "Two actions cannot share a combination — … macOS keeps … and will not give them up." | remove | ambient macOS essay |
| "Two actions cannot share a combination." | keep | the rule that refuses a press |
| "Allow always runs every guarded action on every bot without asking. Auto is the safer default." | keep | destructive warning |
| `CacheCopy.limitFooter` | remove | explains the limit |
| `CacheCopy.usageFooter` | remove | explains the counts |
| `CacheCopy.sectionsFooter` / `resetFooter` | keep | warns what is deleted |

### `Credentials/VaultPane.swift`, `Sidebar/BotSessionsSheet.swift`, `Sidebar/BotCategorySheet.swift`, `Sidebar/SidebarBotList.swift`, `Views/MacBotSettingsSheet.swift`, `Onboarding/*`, `Pairing/AccountSignInSheet.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "Secrets your bots use, kept on this host. A value is written once and never shown again …" | remove | footer essay |
| "Searches conversation titles and their newest line, as you type." | remove | restates the field |
| "The conversation on screen is the bot's own chat; if the host does not list it either, …" | remove | explanation of a nothing |
| "The host has not answered a session list yet." | keep | one-line state |
| "Groups are stored on the host, so the phone and this Mac show the same ones." | remove | ambient host fact |
| "Every device that shows this group shows the new name." | remove | ambient host fact |
| "A bot with no group sits in Uncategorized." | keep | consequence of the action |
| "“{bot}” moves into it." | keep | outcome of the action |
| "The bots in it move to Uncategorized. Nothing is deleted but the group." | keep | destructive reassurance |
| "Who this bot is: the persona and the SOUL.md it reads on every turn …" | remove | section essay |
| "The agent that answers as this bot. Changing it keeps the conversation …" | remove | section essay |
| "A small {bot} that floats above your windows … nothing about it is stored on the host." | remove | section essay |
| "Shown under this bot's name in the list. Stored on the host …" | remove | restates the field |
| "Removes {bot} from the host and from every device. The host keeps an archive of its files …" | keep | destructive warning |
| "Each host keeps its own credential, its own conversations and the bot it had open …" | remove | ambient host fact |
| "You have {n} saved." | keep | state, with the list below |
| "Requires Docker. The container keeps its data in a volume named `duned-data`." | remove | second sentence ambient |
| "On the host itself. From another machine, use the address you type next, plus `/setup`." | keep | names the next step |
| "Use the username and password of an account on the host. This works from anywhere …" | remove | second sentence ambient |
| "The host answers with its own refusal — a wrong password and a throttled window …" | remove | explains error copy |

### `Views/MacModelSheet.swift`, `Workspace/MacBotToolsSheet.swift`, `Workspace/MacToolForms.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "The model becomes this bot's default. The conversation you have open keeps the model it started with — reset it to use the new one. The effort level applies from the next turn." | remove | three facts in one essay |
| "New turns use this model; the open conversation keeps the one it started with." | keep | consequence of Save |
| "Left on inherit, pictures go to whatever model answers this bot's turns. A separate vision model is cheaper when the main one is expensive — it is the model `vision_analyze` and the host's own image handling call." | remove | explains the mechanism |
| "Left on inherit, pictures go to the model that answers this bot's turns." | keep | what the row inherits |
| "This host keeps a bot's MCP servers beside its binding, and hands them to the agent when it opens a session." / "…A change is picked up when the bot's next session opens — an agent is given its servers once…" | remove | explains when a switch lands |
| "{n} of {m} on." (MCP footer) | keep | one-line status |
| "Lowercase letters, digits and single hyphens, starting and ending with a letter or digit. It becomes the folder the skill lives in, and the name {bot} reaches for." | remove | second sentence ambient |
| "Lowercase letters, digits and single hyphens, starting and ending with a letter or digit." | keep | constraint |

## Sources/DuneUI — the shared panes

### `BotSettingsPanes.swift` (Defaults, Backup)

| String | Decision | Reason |
| --- | --- | --- |
| "Cleared. New bots start from this host's built-in again, and the box shows it above." | keep | outcome; trimmed to one clause |
| "Built into this host — edit it and Save to make it yours" | keep | owner asked for it by name |
| "Your default — new bots start from this" | keep | provenance |
| "No default yet — type the instructions a new bot should start with." | keep | state plus next step |
| "Type the instructions a new bot should start with." (placeholder) | keep | placeholder |
| "{n} bots — name, description, soul, memory, notes and routines. Conversations are not included …" | remove | explains the export |
| "Copied. Paste it into the other platform's bot, then import the zip it gives you." | keep | names the next step |
| "Could not write the file: …" / "The host did not answer with a backup." | keep | failure |

### `DesktopSettingsSection.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "The command is run on the host, in a shell — not in this app. This app only reports …" | remove | footer essay |
| "A bot can drive native apps by element instead of by pixel." | remove | explains the row above |
| "This host's image has no screen. Xvfb, x11vnc and Chromium are installed by the image, not by a bot." | remove | ambient host detail |
| "Xvfb, x11vnc and Chromium are in this image." | remove | restates "Installed" |
| "To add a screen, run this on the host:" | keep | names the next step |
| "Missing from this image: {packages}." | keep | failure detail |
| "The host's desktop could not be read." + the host's sentence | keep | failure |
| "The host sent no command for this." | keep | state |

### `BotComputerPane.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "live preview · tap Open screen to watch, Take over to type" | remove | restates the buttons |
| "Live preview" | keep | one-line state |
| "This host has no desktop packages installed yet." | keep | failure/state |
| "The screen is stopped. Start it, or let {bot} start it on its next use." | keep | names the next step |
| "The host did not hand over control of this screen." | keep | host refusal |
| "The stream stopped. Open the screen again to reconnect." | keep | outcome plus next step |

### `BotNotesSheet.swift`, `BotMemorySheet.swift`, `BotMemoryEditor.swift`, `BotRoutinesSheet.swift`, `RoutineEditorSheet.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "What is next with {bot}? Errands, questions, things to pick up later." (placeholder) | keep | placeholder |
| "Stored on the host — every device reads this same note." | remove | where-it-lives note |
| "Both files are replayed into every turn this bot takes. Edit one and the bot reads …" | remove | explains the files |
| "Anything written here is visible to {bot} on every turn — secrets do not belong in it." | keep | warning |
| "No file yet — opened empty; the first save creates it." | keep | state; trimmed |
| "{bot} reads {file} on its next turn. This replaces the whole file on the host." | keep | consequence of Save |
| "Routines are the jobs this bot runs on a schedule … applies to every device." | remove | section essay |
| "{bot} has nothing scheduled. Tap + to add one, or ask it in chat." | keep | names the next step |
| "…will never fire again. This cannot be undone." | keep | destructive warning |
| "Times are this phone's clock; the host resolves them in the profile's timezone." | remove | ambient host fact |
| "Results are always kept in the routine's history too." | remove | ambient reassurance |
| "Every morning, check the weather…" (placeholder) | keep | placeholder |

### `BotAdminViews.swift`, `GroupChatViews.swift`, `BotPairSheet.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "The profile is removed from the host. A copy is kept on the server for a week." | keep | destructive warning |
| "Saved — this is the text {bot} reads on its next turn." | keep | outcome |
| "A turn already running keeps the text it started with; the next turn reads this." | remove | explains the mechanism |
| "Put two or more bots in one room and they can read and answer each other." | remove | explains the feature |
| "Messages one bot sends the other are recorded here from now on." | remove | explains the pane |
| "Couldn't read this bot's {kind}." | keep | failure |

### `ClientLogView.swift`, `ConversationAdmin.swift`, `PushRelaySettings.swift`, `LaunchAtLoginStatus.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "The app writes here when it connects, fails, retries or loses a message — …" | remove | empty-state essay |
| "The entries are deleted from this device. Nothing on the host changes." | keep | destructive warning |
| "This conversation's words stay on the host. Its transcript is not readable from here …" | remove | explains the archive |
| "This is the archive's record, not a reopened chat." | keep | one-line state |
| "Install **Bark** (free, App Store), open its settings, copy the URL … makes notifications work with the app closed." | remove | essay; trimmed to the step |
| "Install **Bark**, copy the URL it shows, and paste it here." | keep | names the next step |
| "Resetting or archiving this bot's conversation keeps every message here." | keep | reassurance |

### `OpenBotAvatar/OpenBotAvatarEditor.swift`, `BotIconGallery.swift`

| String | Decision | Reason |
| --- | --- | --- |
| "Preview shows the state you pick. Every state edits the same definition — …not eight." | remove | second sentence ambient |
| "Preview shows the state you pick." | keep | how to use the pane |
| "Classic face: one of the bodies and palette colours this app already ships. Saving it clears any drawn avatar this bot has." | remove | first sentence ambient |
| "Saving clears any drawn avatar this bot has." | keep | destructive warning |
| "Drawn as a lit, refracting surface on this device." / "Drawn as a painted surface …" | remove | describes the renderer |
| "{bot} wears a Classic face — a shipped body and a palette colour." | remove | restates the preview |
| "Picking a face replaces it; Save clears the drawing." | keep | destructive warning |
| "One path in a 0 0 100 100 box plus the eye pair … pastes in unchanged." | remove | format essay |
| "Any body, any colour — the bot list, the chat header and your own message bubbles all take it." | remove | explains the gallery |

## Apps/DuneMobile — Settings and bot panes

| String | Decision | Reason |
| --- | --- | --- |
| "The one OpenCode login this host gives every bot. Written owner-only where the CLI reads it …" | remove | footer essay |
| "What the host holds for your bots, by name. Values are written once and never shown again." | remove | restates the row |
| "What this phone keeps so bot lists, chats and files open without the host. …" | remove | footer essay |
| "A banner and a badge when a bot replies … A chat on screen never notifies." | remove | footer essay |
| "Connect a server takes an address and an account … Signing out ends this phone's pairing…" | remove | footer describing verbs |
| "Signing out ends this phone's pairing." | keep | consequence |
| "Each host keeps its own credential, its own conversations and the bot it had open …" | remove | ambient host fact |
| "The host compacts a conversation on its own when it nears the model's window …" | remove | footer essay |
| "A timestamped record of this phone's connections, retries and failures. …" | remove | ambient description |
| "When something goes wrong, copy the line at the time it happened." | keep | names the next step |
| "Download opens the install link in Safari; AltStore … This app never installs anything by itself." | remove | ambient description |
| "Version and build come from this app's bundle; the protocol version is the one this phone claimed …" | remove | ambient description |
| "Off means this bot never buzzes. Its replies still count on its row and in the badge." | remove | explains the toggle |
| "Revoke removes a device's access on the host. That cannot be undone — …" | keep | destructive warning |
| "The host deletes this device's refresh token immediately, and any open websocket ticket stops working." | keep | destructive consequence |
| "Puts the keyboard away when a message goes, so the reply is not half hidden." (and the other toggle subtitles) | keep | one line per control |
| "Let your bots read and act in your own accounts. …" / key blurbs / key-sheet blurb | remove | header and card essays |
| "Still not connected — finish in Safari, then pull to refresh." | keep | outcome plus next step |
| "The prompt this bot is built on and the notes it carries into every turn …" (Identity footer) | remove | section essay |
| "The agent that answers as this bot. …" (Harness footer) | remove | section essay |
| "A generated avatar replaces this bot's picture. …" (Avatar footer) | remove | section essay |
| "Shown under this bot's name in the list. …" (Description footer) | remove | restates the field |
| "Removes {bot} from the host and from every device. …" | keep | destructive warning |
| "Skills are what this bot can do: each one is a folder its harness loads …" | remove | intro essay |
| "MCP servers give this bot tools from outside Dunebot. …" | remove | intro essay |
| "off — its SKILL.md is set aside, so the next turn does not load it" | remove | restates the switch |
| "off" | keep | state |
| "{n} of {m} on." (MCP footer) | keep | one-line status |
| "Lowercase letters, digits and single hyphens, starting and ending with a letter or digit." | keep | constraint |
| "Leave it empty and the list shows the name alone." | keep | what the field does |
| "The line the Skills list prints under the name. …" | remove | restates the field |
| "The program this host runs to start the server … for example `npx` with `-y` and `server-github`." | remove | first clause ambient |
| "For example `npx` with `-y` and `server-github`." | keep | example for the field |
| "Passed to the command as its environment. The value is sent once and never read back …" | keep | security fact |
| "Your password is sent to the host once and never stored on this phone. The host answers with a session …" | remove | second sentence ambient |
| "Sent once, and never stored on this phone." | keep | privacy fact |
| "Groups live on the host, so the Mac shows the same ones. A bot with no group sits in Uncategorized." | remove | first sentence ambient |
| "A bot with no group sits in Uncategorized." | keep | consequence |
| "You have {n} saved. Pick the one to open; …" | remove | second sentence ambient |
| "You have {n} saved." | keep | state |

### `Apps/DuneMobile` — the bot sheets and the session list

| String | Decision | Reason |
| --- | --- | --- |
| "The model that looks at pictures. Inheriting sends them to whatever answers the bot's turns; a separate one is cheaper when the main model is expensive." | remove | explains the mechanism |
| "Inheriting sends pictures to the model that answers the bot's turns." | keep | what the row inherits |
| "Newest first. OPEN is the conversation this bot opens with; anything else was started on the host — a routine's run, another bot, or a terminal." | remove | second clause ambient |
| "Newest first. OPEN is the conversation this bot opens with." | keep | what the marker means |
| "The host lists no conversations for {bot}. The chat this bot opens with counts as one — if it is missing too, the connection has not answered a session list yet." | remove | explains the explanation |
| "The host has not answered a session list yet." | keep | one-line state |
| "This phone forgets its thread with {bot} and starts a new one on the next message. The old conversation stays on the host, and you can still open it there." | remove | second sentence ambient |
| "This starts a new thread on the next message; the old conversation stays on the host." | keep | destructive consequence |

## duned/src/web — the browser's settings pages

| String | Decision | Reason |
| --- | --- | --- |
| `/app/settings`: every row note ("Every bot on this host, with the face …", "Everything waiting on an answer …", "What a new bot starts from …", "The owner's groups …", "Scheduled prompts for a bot …", "Model providers and their keys …", "The keys other services need …", "The secrets a bot asks for …", "Push and sounds for this device.", "How much of a conversation is kept …", "The Mac's keyboard shortcuts …", "The bot's own desktop: …", "This bot's files in its harness home …", "The skills this bot can load …", "The MCP servers this bot's sessions are given …") | remove | row notes on what lives where |
| "/app/settings": "Enter sends, Shift+Enter breaks the line. The apps' further chat behaviour …" | remove | explains a disabled row |
| "/app/settings": "X, VNC and Chromium are in this image: every bot has a screen it can drive." | remove | ambient host detail |
| "/app/settings": "On. A bot can address native applications by element instead of by pixel." | remove | explains the row |
| "/app/settings": "Change it on the host, not here: this is the installer's own command …" | remove | explains the row |
| "/app/settings": "Requests arrive through the tailscale sidecar: HTTPS, tailnet-only. …" | remove | describes the mode |
| "/app/settings": "This page records what the host is running; it cannot switch it. To move to Tailscale, put a key in `TS_AUTHKEY` and start the compose profile that runs the sidecar." | keep | limitation plus next step |
| "/app/settings": "The record and the running host disagree: …" | keep | warning |
| "/app/settings": "Signed in as {user} on this browser's own session. Signing out ends it here …" | remove | second sentence ambient |
| "/app/settings": "Signed in as {user}" | keep | state |
| "/app/settings": "Set up from the command line (`duned user add`)." | keep | state |
| "/app/settings": "Dunebot {v} · web app served by this host's duned." | remove | explains the row |
| `/app/categories`: "The rail still draws the grouping the engine reports …" | remove | explains the engine |
| `/app/categories`: "This page cannot create, rename or reorder groups on a host with an engine." | keep | the refusal |
| `/app/categories`: "Nothing was changed and nothing will be written until the file parses. It is `categories.json` …" | remove | second clause ambient |
| `/app/categories`: "Nothing was changed; nothing is written until the file parses." | keep | outcome |
| `/app/categories`: "A group is a heading in the rail. Its name is what the apps read as a bot's `category` …" | remove | explains the concept |
| `/app/categories`: "At most {n} characters; two names that differ only by case are one group." | keep | constraint |
| `/app/categories`: "A bot is filed from its own panel …, which writes the same file this page edits." | remove | where-to-go note |
| `/app/categories`: "Deleting a group does not delete its bots …" | keep | destructive reassurance |
| `/app/routines`: "The scheduler is a task inside duned. While the host is off … never once per missed hour." | remove | host essay |
| `/app/routines`: "A routine runs one turn at that bot's harness … like any other." | remove | explains the feature |
| `/app/skills`: "A skill is a folder holding a `SKILL.md` …" | remove | explains the concept |
| `/app/skills`: "…read-only on this page — editing or deleting one would be undone by the next restart. …" | remove | explains the mechanism |
| `/app/skills`: "A skill bundled with this host is read-only here. A skill you added can be switched off or removed." | keep | constraint |
| `/app/skills`: "These ship inside duned. Installing one writes it … at the next restart." | remove | first clause ambient |
| `/app/mcp`: "An MCP server is a tool source … not in a turn that is already running." | remove | explains the feature |
| `/app/mcp`: "A value in `env` or `headers` is written to that file (owner-only) and is never shown again …" | remove | explains the masking |
| `/app/mcp`: "A value in `env` or `headers` is written owner-only and never shown again." | keep | security fact |
| `/app/library`: "The bot's harness home: what it writes, and what it is configured with. …" | remove | first clause ambient |
| `/app/library`: "Read-only here: this page lists, opens and shows." | keep | constraint |
| `/app/rooms`: "They answer in the order they are listed here … Membership is fixed when the group chat is made." | remove | explains the feature |
| `/app/rooms`: "Deleting disbands the room on every device. Its messages are kept." | keep | destructive warning |
| `/app/computer`: "The apps' Computer pane shows the same sentence; this page cannot offer a screen …" | remove | first clause ambient |
| `/app/computer`: "This page cannot offer a screen this host does not have." | keep | the refusal |
| `/app/bots/{bot}`: "This bot's files in its harness home, with their sizes and times." | remove | restates the link |
| `/app/bots/{bot}`: "Changing it takes effect on the next turn; a running conversation keeps the one it opened with." | remove | explains the mechanism |
| `/app/bots/{bot}`: "Your own plan for this bot. Never injected into a turn." | remove | first clause ambient |
| `/app/bots/{bot}`: "Your own plan for this bot; never sent to it." | keep | the fact |
| `/app/bots/{bot}`: "Persona — who this bot is, the text it is told to be on every turn." | remove | restates the title |
| `/app/bots/{bot}`: "An instruction document replayed into every turn." | remove | restates the field |
| `/app/bots/{bot}`: "The skills this bot's harness loads. Off is reversible: the file is renamed, not deleted." | remove | first clause ambient |
| `/app/bots/{bot}`: "Off is reversible: the file is renamed, not deleted." | keep | reassurance |
| `/app/bots/{bot}`: "The servers this bot's next session is given. Removing one deletes its entry …" | remove | explains the mechanism |
| `/app/bots/{bot}`: "Scheduled prompts for this bot. The host serves the list; editing a schedule is the apps' sheet." | remove | first clause ambient |
| `/app/bots/{bot}`: "Editing a schedule is in the apps." | keep | points elsewhere |
| `/app/bots/{bot}`: "Which heading this bot is filed under in the sidebar. The roster reads the host's file …" | remove | explains the mechanism |
| `/app/bots/{bot}`: "Removes the binding, the harness home and the conversation from this host. It is a question first …" | keep | destructive warning |
| `/app/bots/{bot}`: "What the bot remembers in MEMORY.md and USER.md." | remove | restates the row |
| `/app/bots/{bot}`: "This bot has no skills of its own." / "No MCP servers are configured for this bot." | keep | state |

## What was not touched

- Every accessibility label, hint and `.help` string, in both apps.
- Error, refusal and warning sentences — including long ones — because they are the host talking.
- Chat content, transcripts, fixtures and the avatar geometry data: not pane text.
- Anything on a row that a person needs to understand what will be destroyed.
- The host's own per-driver `lines` on the **browser's** providers page: that page is where the host
  describes what each harness reads, and the lines are the host's words, not a pane's caption. The
  app rows stopped printing them; the host route did not change.
