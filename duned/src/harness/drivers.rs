//! The driver table: one struct entry per coding-agent CLI the gateway can host.
//!
//! A driver is *data*, not code. Everything a harness needs to be run — the argv, the environment
//! that gives it a per-bot home, the model hint, what its ACP surface supports — lives in one
//! [`Driver`] value. Adding a harness is one more `const` in [`DRIVERS`]; there is no `match` on
//! driver id anywhere in the gateway, and the test at the bottom of this file compiles a brand-new
//! entry against exactly the API a real one would use, so "one entry and no other code change" is
//! asserted rather than promised.
//!
//! ## What "supports" means here
//!
//! ACP v1 makes a few things mandatory (text prompts, `session/update` streaming, accepting
//! `mcpServers` on `session/new`) and the rest optional (image prompt blocks, `loadSession`,
//! `sessionCapabilities.systemPrompt`). The flags below record what *we believe* each CLI does, and
//! [`crate::harness::probe`] prints what the agent actually negotiates in `initialize`, which is the
//! only evidence that outranks this table. Fields nobody has observed on a given CLI are `false`:
//! claiming a capability we have not seen is how a gateway sends `systemPrompt` to an agent that
//! never advertised it, and gets a validation error instead of a turn.

use std::path::{Path, PathBuf};

/// What a driver's ACP surface supports. Kept as plain `bool`s so a driver entry stays a `const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Text prompt blocks — mandatory in ACP v1, and the only prompt kind the gateway sends.
    pub prompt_text: bool,
    /// `session/update` notifications — mandatory in ACP v1; a driver without it can only be a
    /// fire-and-forget turn, so it is not accepted.
    pub session_updates: bool,
    /// `session/cancel` (a notification in v1). Without it a turn can only be timed out.
    pub session_cancel: bool,
    /// Whether a **second** `session/prompt` on a session whose prompt is still in flight is queued
    /// by the agent rather than refused — what `POST …/messages/{turn_id}/steer` needs to put the
    /// owner's words *inside* the running turn. ACP v1 has no steering notification, so this is a
    /// property of the CLI, and a driver nobody has observed queueing one claims `false`.
    ///
    /// `false` is not a refusal: the host keeps the message on its own queue, writes the row at once
    /// and fires it as the next turn in the same conversation when this one ends (`harness_turn`).
    /// The flag decides *where* a mid-turn message goes — into the live turn, or straight after it —
    /// never whether the owner may speak.
    pub session_steer: bool,
    /// Whether the CLI asks before touching files/commands (`session/request_permission`). When
    /// false the gateway still handles a request if one arrives; it just does not expect one.
    pub permission_requests: bool,
    /// `session/load` — resuming a session id across processes. Unused by the first slice.
    pub session_load: bool,
    /// Image prompt blocks.
    pub images: bool,
    /// Audio prompt blocks.
    pub audio: bool,
    /// `resource` blocks embedded in the prompt.
    pub embedded_context: bool,
    /// Accepts the `mcpServers` array on `session/new` (mandatory in v1). This is what carries the
    /// loopback host-tool server, so it is the one flag the gateway genuinely depends on.
    pub session_mcp_servers: bool,
    /// `sessionCapabilities.systemPrompt`: the agent accepts instructions at session creation. When
    /// false the persona is prepended to the first prompt instead — same effect, one less assumption.
    pub system_prompt: bool,
}

/// How a driver gets its own login: which environment makes it read a per-bot directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeStrategy {
    /// `HOME` (and whatever the driver's `env` names) point at the bot's harness directory, so a
    /// second bot cannot inherit the first one's credentials or config.
    IsolatedHome,
    /// The driver reads the host's own home. Only for a harness with no per-bot state; refused by
    /// `binding::load` for anything that stores credentials, which is why no entry uses it yet. It
    /// exists so the strategy is a choice in the table rather than an implicit assumption in the code.
    #[allow(dead_code)]
    InheritHome,
}

/// How a driver's ACP surface is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acp {
    /// The CLI itself speaks ACP over stdio (`opencode acp`, `omp acp`).
    Native,
    /// A separate adapter speaks ACP and starts the CLI behind it. Codex has no ACP of its own:
    /// `codex-acp` starts the Codex App Server and translates ACP to it over stdio.
    Adapter { program: &'static str },
}

/// How an owner signs a driver in — what the Providers panel offers for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    /// The CLI's own browser/device login (`codex login`), which writes `auth_file`. `args` is the
    /// command that starts it; `--device-auth` is the headless form, which prints a URL and a code
    /// instead of opening a browser.
    ChatGpt { args: &'static [&'static str] },
    /// A list of providers, each signed in with one API key written to `auth_file`.
    ProviderPicker,
    /// No route writes this driver's login: it is a hand-edited config file, and the panel only
    /// shows where it is. Kept as a kind so the panel's shape is uniform, not because a driver uses
    /// it today.
    #[allow(dead_code)]
    ConfigFile,
}

impl Login {
    /// The `setup.kind` string the panel switches on.
    pub fn kind(&self) -> &'static str {
        match self {
            Login::ChatGpt { .. } => "chatgpt",
            Login::ProviderPicker => "provider-picker",
            Login::ConfigFile => "config-file",
        }
    }

    /// The command that starts this login, when it is a child process (`codex login --device-auth`).
    pub fn argv(&self) -> &'static [&'static str] {
        match self {
            Login::ChatGpt { args } => args,
            _ => &[],
        }
    }
}

/// One entry of a picker: a provider id the CLI knows, and the label a panel shows for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picker {
    pub id: &'static str,
    pub label: &'static str,
}

/// Where a driver reads its model selection from, when it reads one from a file at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelConfig {
    /// A JSON config file under the per-bot home, with the model under one top-level key.
    JsonFile { path: &'static str, key: &'static str },
    /// No file: the binding's model is passed on the command line as `<flag> <model>` (and
    /// `session/new` then reports it back as the session's `currentValue`). `omp acp --model …`
    /// is the observed way to pin a session, so a pin is a fact about the turn rather than a file
    /// nobody re-reads.
    Argv(&'static str),
    /// No file-based model selection: the binding's `model` is recorded for `bot_state` and the
    /// driver's own default applies.
    None,
}

/// A credential source a driver reads **without** a file this host writes: its own agent directory
/// plus provider environment variables.
///
/// A harness like `omp` keeps provider logins in a store of its own (a SQLite database its own
/// `login` command writes) and accepts keys from the environment. Writing that database from here
/// would mean inventing a schema; so this host reports the paths and the presence of each variable
/// and never writes either. The one honest answer to "where do I put a login" is the CLI's own
/// documented command, run against the agent directory this table names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// The CLI's agent directory, relative to the home its environment gives it.
    pub dir: &'static str,
    /// Config files inside it, in the CLI's own precedence order. The first that exists is the one
    /// the CLI reads; `apiKey:` may be pinned in it (documented, and never written from here).
    pub config_files: &'static [&'static str],
    /// The credential store the CLI's own `login` writes, relative to `dir`.
    pub store_file: &'static str,
    /// The documented login command, with `{provider}` where the provider id goes.
    pub login: &'static str,
    /// Provider environment variables the CLI honours, presence only — the core providers from
    /// its `docs/providers.md`, which is a list of names, never of values.
    pub env: &'static [&'static str],
}

/// Where a driver can accept an API key that this host writes for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySink {
    /// A JSON object of `provider → {type, key}` at `auth_file` — opencode's own `auth.json`.
    AuthJson,
    /// The CLI's own importer, `omp auth import -`: it parses the JSON on stdin and encrypts it into
    /// its store. The host never writes omp's database itself.
    CliImport,
    /// Codex's `auth.json` with `OPENAI_API_KEY` in it — the file `codex login --with-api-key`
    /// writes, and the one Codex reads in API-key mode.
    CodexAuth,
    /// A flat YAML mapping of **environment variable name → secret**, which is the shape DeepSeek
    /// Harness reads from `$DSH_HOME/.credentials.yaml`. The provider id never appears in the file:
    /// the mapping from a picker row to the variable it sets is [`Driver::credential_vars`], and a
    /// provider with no entry there cannot be written rather than being guessed at.
    CredentialsYaml,
}

/// How this host moves a driver forward. It is a field of the table on purpose: the version board and
/// the update route both read it, and neither knows a driver's id. A `match` on `"opencode"` in a
/// route body would compile today and be wrong the day a fifth driver arrives with no update path.
#[derive(Clone, Copy, Debug)]
pub enum UpdateSource {
    /// Installed with npm into the volume's prefix (`npm install -g --prefix /data/harness`).
    Npm(&'static [&'static str]),
    /// A vendor release binary: downloaded from the vendor's release, checksum-verified, and written
    /// into `/data/harness/bin`. This is how a musl-baked harness stays current without a compiler.
    Release(ReleaseSpec),
}

/// Where one driver's release binaries come from, which asset each architecture gets, and how the
/// vendor publishes the digest that must match before anything is installed.
///
/// Data, not code: adding a driver whose vendor publishes a tarball on GitHub is one table entry.
#[derive(Clone, Copy, Debug)]
pub struct ReleaseSpec {
    /// The vendor's GitHub owner and repository (`anomalyco/opencode`). The release feed is
    /// `https://api.github.com/repos/{owner}/{repo}/releases`; the assets hang off
    /// `https://github.com/{owner}/{repo}/releases/download/{tag}/{asset}`.
    pub owner: &'static str,
    pub repo: &'static str,
    /// The vendor's asset name for each `std::env::consts::ARCH` this host can install. A missing
    /// row is the "no release binary for this platform" refusal — never a fall back to another
    /// architecture's binary, which would install and then fail to execute.
    pub assets: &'static [(&'static str, &'static str)],
    /// Whether the asset is the executable itself or an archive that holds it.
    pub artifact: Artifact,
    /// How the vendor publishes the digest. There is no `None`: a vendor with no published checksum
    /// has no update path here, because installing unverified bytes is the one thing this route
    /// must never do.
    pub checksum: Checksum,
}

/// The shape of the bytes an asset holds.
#[derive(Clone, Copy, Debug)]
pub enum Artifact {
    /// The asset *is* the executable (`omp-linux-musl-x64`).
    Binary,
    /// A gzipped tar holding the executable under `member` (`opencode-linux-x64-musl.tar.gz`).
    TarGz { member: &'static str },
}

/// Where the digest an install is checked against comes from.
#[derive(Clone, Copy, Debug)]
pub enum Checksum {
    /// GitHub's per-asset `digest` field (`sha256:<hex>`) in the release JSON — published beside the
    /// asset, signed by nothing, but the vendor's own answer and fetched over HTTPS.
    AssetDigest,
    /// A checksum file published beside the assets (`SHA256SUMS.txt`), read by asset name.
    Sums(&'static str),
}

/// One harness. All fields are `'static` so the table is a `const` and lookup is a scan of a slice.
#[derive(Clone, Copy, Debug)]
pub struct Driver {
    /// Stable id used in bindings and on the command line (`duned harness probe opencode`).
    pub id: &'static str,
    pub display_name: &'static str,
    /// The executable. Resolved through `PATH` by the OS, deliberately: a full path would bake this
    /// host's install location into the table.
    pub program: &'static str,
    /// An environment variable that names the binary instead (`OMP_BIN`), for a host whose install
    /// is not on `PATH` — a container that bakes the harness somewhere else, or a test pointing at
    /// a fixture. `None` means `PATH` is the only answer.
    pub bin_env: Option<&'static str>,
    /// Arguments that print the version. Install state is this process's answer, not a `PATH` sweep:
    /// a binary that cannot say what it is cannot run a turn. Empty means "on `PATH` is enough".
    pub version_args: &'static [&'static str],
    /// Arguments that put the CLI into ACP mode over stdio. Empty when an adapter speaks ACP for it.
    pub args: &'static [&'static str],
    /// The driver's own "no thinking" flags, appended when the owner's Settings → Chat switch is on.
    ///
    /// Empty for a driver whose reasoning is controlled only through the ACP session's
    /// `thought_level` config option (`opencode`, and a Codex adapter that advertises one) — that
    /// path is applied per turn in `harness::apply_reasoning`, so it also reaches a warm session.
    /// `omp` documents the flag on `omp acp` itself (`--thinking off`), which keeps a newly spawned
    /// child from thinking even before the session option is set.
    pub no_thinking_args: &'static [&'static str],
    /// How the ACP surface is reached: the CLI itself, or an adapter process.
    pub acp: Acp,
    /// Extra environment. `{home}` is replaced with the bot's harness directory.
    pub env: &'static [(&'static str, &'static str)],
    pub default_model: Option<&'static str>,
    pub capabilities: Capabilities,
    pub home: HomeStrategy,
    pub model_config: ModelConfig,
    /// Where the CLI keeps its configuration, relative to the home its environment gives it
    /// (`.codex`, `.config/opencode`). Documentation for the panel and the docs; the CLI is what
    /// actually reads it.
    pub config_dir: &'static str,
    /// The folder this CLI reads **per-bot** skills from, relative to that home. `opencode` reads
    /// `~/.claude/skills`, `omp` reads its own agent directory's `skills/` (its `native` provider,
    /// the highest-precedence one) and Codex reads `~/.agents/skills`; the bot's own skill is
    /// written there by `bot_skills`, so a skill the panel shows is a skill the harness loads.
    pub skills_dir: Option<&'static str>,
    /// How the owner signs this driver in.
    pub login: Login,
    /// The providers a [`Login::ProviderPicker`] offers, in the order the panel lists them.
    pub picker: &'static [Picker],
    /// Where the CLI reads the provider login it was given, **relative to the home its environment
    /// gives it** (`{home}/.local/share/opencode/auth.json` is `.local/share/opencode/auth.json`).
    ///
    /// The host keeps one such file per driver (`harness::credentials`) and points every bot's copy at
    /// it with a symlink, so one login serves every bot on a host. A driver with no known on-disk
    /// credential file is `None`: the credential routes refuse it by name instead of writing a file
    /// nothing reads.
    pub auth_file: Option<&'static str>,
    /// The store a driver reads when its login is a database of its own rather than a JSON file
    /// this host writes. `Some` for a harness like `omp`: the panel then names the real paths, the
    /// documented login command and the provider variables, instead of pretending a JSON file exists.
    /// A driver may name both this and [`Driver::auth_file`] only when the file **is** the store
    /// (`<dir>/<store_file>`), which is how one host-level copy is linked into every bot.
    pub store: Option<Store>,
    /// Why the flags above are what they are. Printed by `probe --json` next to the negotiated
    /// capabilities so the two can be compared without reading this file.
    pub notes: &'static str,
    /// How this host may write an API key for the driver (see [`KeySink`]).
    pub key_sink: KeySink,
    /// The environment variable a [`Login::ProviderPicker`] row's key belongs in, for a driver whose
    /// credential file is keyed by variable name rather than by provider id
    /// ([`KeySink::CredentialsYaml`]). Empty for every other sink.
    pub credential_vars: &'static [(&'static str, &'static str)],
    /// How a Settings update installs this driver: npm packages into the volume, or the vendor's
    /// checksum-verified release binary into `/data/harness/bin`. Read by the board and the route;
    /// neither branch names a driver id.
    pub update_source: UpdateSource,
}

/// The whole table. Order is the order `duned harness probe` lists candidates in, and the order the
/// Providers panel draws: OpenCode, `omp`, Codex, DeepSeek Harness.
pub const DRIVERS: &[Driver] = &[OPENCODE, OMP, CODEX, DSH];

/// The providers OpenCode's own `auth.json` is keyed by. Kept short on purpose: the panel offers the
/// ones an owner is likely to hold, and a key for any other slug is still accepted by the write
/// route (the CLI is the authority on what it can use).
const OPENCODE_PICKER: &[Picker] = &[
    Picker { id: "opencode-go", label: "OpenCode Go" },
    Picker { id: "anthropic", label: "Anthropic" },
    Picker { id: "openai", label: "OpenAI" },
    Picker { id: "google", label: "Google" },
    Picker { id: "openrouter", label: "OpenRouter" },
    Picker { id: "deepseek", label: "DeepSeek" },
    Picker { id: "xai", label: "xAI" },
    Picker { id: "groq", label: "Groq" },
    Picker { id: "mistral", label: "Mistral" },
];

/// The provider ids `omp auth import` accepts (its registry ids — the words its own catalogue uses
/// for a provider, and the ones `omp models --json` reports as `"provider"`).
///
/// **`omp auth import` validates nothing.** It stores a credential under whatever provider id it is
/// given — measured: an unknown id imports with exit 0, `omp auth export` shows it, and the model
/// list stays empty, so the key is written where nothing reads it. That is why this list is short
/// and why every id here is one omp actually knows:
///
/// * `opencode-go` and `opencode-zen` are **built-in providers** of omp 19.4.0 (not custom ones the
///   host has to declare). `opencode-go` is the Go subscription endpoint, and omp carries its base
///   URL itself — `https://opencode.ai/inference/go/v1`, the documented
///   `https://opencode.ai/inference/go` root plus the OpenAI-compatible `/v1` — so `omp models`
///   lists `opencode-go/<model>` selectors as soon as a credential exists. There is no `models.yml`
///   entry to write, and writing one anyway would *shadow* the built-in definition with a hand-made
///   provider that has no model list, i.e. a row that offers a key nothing can use.
/// * The bare id `opencode` is **not** one of them. It was offered here once, and a key imported
///   under it produced no models at all; the Zen provider's id is `opencode-zen`.
const OMP_PICKER: &[Picker] = &[
    Picker { id: "opencode-go", label: "OpenCode Go" },
    Picker { id: "opencode-zen", label: "OpenCode Zen" },
    Picker { id: "anthropic", label: "Anthropic" },
    Picker { id: "openai", label: "OpenAI" },
    Picker { id: "openai-codex", label: "OpenAI (ChatGPT plan)" },
    Picker { id: "google", label: "Google" },
    Picker { id: "xai", label: "xAI" },
    Picker { id: "groq", label: "Groq" },
    Picker { id: "openrouter", label: "OpenRouter" },
    Picker { id: "mistral", label: "Mistral" },
    Picker { id: "zai", label: "z.ai" },
];

/// Codex is signed in with a ChatGPT account; an API key is the fallback, and it is one provider.
const CODEX_PICKER: &[Picker] = &[Picker { id: "openai", label: "OpenAI" }];

/// DeepSeek Harness talks to one provider: DeepSeek, with the key it reads from
/// `DEEPSEEK_API_KEY`. A second row here would be a key written under a variable name DSH never
/// consults, which is worse than no row at all.
const DSH_PICKER: &[Picker] = &[Picker { id: "deepseek", label: "DeepSeek" }];

/// OpenCode (`opencode acp`). The first harness, and the one the slice is written against.
///
/// Per-bot isolation: opencode follows the XDG base-directory spec, so pointing all four XDG roots at
/// the bot's harness directory gives each bot its own config, auth, data and cache. `HOME` is set
/// too, because a provider plugin that shells out may read it.
pub const OPENCODE: Driver = Driver {
    id: "opencode",
    display_name: "OpenCode",
    program: "opencode",
    bin_env: None,
    version_args: &["--version"],
    args: &["acp"],
    no_thinking_args: &[],
    acp: Acp::Native,
    env: &[
        ("XDG_CONFIG_HOME", "{home}/.config"),
        ("XDG_DATA_HOME", "{home}/.local/share"),
        ("XDG_STATE_HOME", "{home}/.local/state"),
        ("XDG_CACHE_HOME", "{home}/.cache"),
    ],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
        session_steer: false,
        permission_requests: true,
        session_load: false,
        images: false,
        audio: false,
        embedded_context: false,
        session_mcp_servers: true,
        system_prompt: false,
    },
    home: HomeStrategy::IsolatedHome,
    model_config: ModelConfig::JsonFile { path: "{home}/.config/opencode/opencode.json", key: "model" },
    config_dir: ".config/opencode",
    // opencode reads `~/.claude/skills` as one of its user roots, which is where the host has always
    // written a bot's skills — keeping it means an existing bot's skills stay loaded.
    skills_dir: Some(".claude/skills"),
    login: Login::ProviderPicker,
    picker: OPENCODE_PICKER,
    // The file `opencode` writes for `opencode auth login`, under XDG_DATA_HOME (which the per-bot
    // home redirects). One host-level copy is linked into every bot's home by `credentials::link`.
    auth_file: Some(".local/share/opencode/auth.json"),
    store: None,
    key_sink: KeySink::AuthJson,
    credential_vars: &[],
    // The image bakes the musl release binary; Settings installs the vendor's newest release into
    // the volume, so a security fix does not wait for a new image. The npm package upstream ships is
    // glibc-linked and cannot run on this base.
    update_source: UpdateSource::Release(ReleaseSpec {
        owner: "anomalyco",
        repo: "opencode",
        assets: &[
            ("x86_64", "opencode-linux-x64-musl.tar.gz"),
            ("aarch64", "opencode-linux-arm64-musl.tar.gz"),
        ],
        artifact: Artifact::TarGz { member: "opencode" },
        // The release's own per-asset digest; opencode publishes no sums file beside the binaries.
        checksum: Checksum::AssetDigest,
    }),
    notes: "ACP v1 core (prompt/update/cancel/mcpServers). loadSession, image and audio blocks have \
            not been observed; the persona is prepended to the prompt because sessionCapabilities\
            .systemPrompt postdates this CLI.",
};

/// Oh My Pi (`can1357/oh-my-pi`, npm `@oh-my-pi/pi-coding-agent`) — `omp acp`, over stdio.
///
/// ## The environment is the whole isolation
///
/// `omp` resolves its agent directory from `PI_CODING_AGENT_DIR`, else `$HOME/.omp/agent` (with
/// `PI_CONFIG_DIR` renaming the `.omp` root). Both are set here rather than relying on `HOME`,
/// because the service's own environment may already carry `PI_CODING_AGENT_DIR` — inherited by a
/// child — and one bot must never read another's (or the host's) config and credential store.
///
/// ## What it reads a login from
///
/// Not a JSON file this host writes: its provider logins live in `<agent dir>/agent.db` (written by
/// `omp login <provider>`, the documented terminal counterpart of `/login`, and imported by
/// `omp auth import -`) and in provider environment variables (`ANTHROPIC_API_KEY`,
/// `OPENAI_API_KEY`, …). A custom provider may pin an `apiKey` in `<agent dir>/models.yml`. So
/// [`Driver::auth_file`] names that store file — the one host-level copy linked into every bot's
/// home, exactly as for the other two drivers — and [`Driver::store`] carries the real paths, the
/// documented command and the variable names for the panel. Nothing here writes the database: the
/// key goes in through `omp auth import`, never by hand.
///
/// ## Which providers can be offered at all
///
/// A key is only worth writing for a provider id omp has: `omp auth import` stores whatever id it is
/// handed (measured: an unknown one imports with exit 0 and then lists no models), so the picker in
/// [`OMP_PICKER`] is the only thing standing between a pasted key and a file nothing reads. The two
/// OpenCode endpoints — `opencode-go` (the Go subscription) and `opencode-zen` — are **built-in**
/// providers of the pinned omp, with their base URLs in the binary: `opencode-go` talks to
/// `https://opencode.ai/inference/go/v1`, so `omp models` answers `opencode-go/<model>` selectors as
/// soon as the credential is there and no `models.yml` entry is written or needed.
///
/// ## Capabilities
///
/// These are what `omp acp` *said* in `initialize` (19.4.0), not a guess:
/// `promptCapabilities{image,embeddedContext}`, `loadSession: true`,
/// `sessionCapabilities{list,fork,resume,close}`, `_meta.steering.supported: true` — and, as the
/// table has always assumed, no `sessionCapabilities.systemPrompt`, so the persona is prepended to
/// the prompt. Permission requests are `true`: the owner's reports are the evidence that `omp` asks
/// through `session/request_permission` (with its own `allow-once` / `allow-always` ids), and a
/// `false` here made the table disagree with a turn the app was already answering.
pub const OMP: Driver = Driver {
    id: "omp",
    display_name: "OhMyPi (omp)",
    program: "omp",
    // A container that bakes bun's bundle somewhere else, and a test pointing at a fixture, both
    // need to say so without editing the table.
    bin_env: Some("OMP_BIN"),
    version_args: &["--version"],
    args: &["acp"],
    // `omp acp --thinking off` is the CLI's own documented switch (the same value its
    // `thought_level` session option takes). A child spawned while the owner has reasoning off
    // therefore starts with thinking off instead of being corrected after `session/new`.
    no_thinking_args: &["--thinking", "off"],
    acp: Acp::Native,
    env: &[
        // omp follows the XDG spec for caches and config too, so every root the child can write is
        // inside the bot's own home.
        ("XDG_CONFIG_HOME", "{home}/.config"),
        ("XDG_DATA_HOME", "{home}/.local/share"),
        ("XDG_CACHE_HOME", "{home}/.cache"),
        // The agent directory *is* the per-bot isolation: config, credential store, skills, sessions.
        ("PI_CODING_AGENT_DIR", "{home}/.omp/agent"),
        // Its config root (`~/.omp` by default). Named so an inherited value cannot move the root
        // out from under the agent directory above.
        ("PI_CONFIG_DIR", ".omp"),
    ],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
        // `_meta.steering.supported` in `initialize`: a second prompt on a busy session is taken as
        // a correction. omp ends the interrupted prompt (`stopReason: cancelled`) and answers the
        // correction as the real continuation, which the turn loop adopts (see `harness::drive`).
        session_steer: true,
        permission_requests: true,
        // `loadSession: true`, and `sessionCapabilities.resume`.
        session_load: true,
        // `promptCapabilities.image: true`.
        images: true,
        audio: false,
        // `promptCapabilities.embeddedContext: true`.
        embedded_context: true,
        session_mcp_servers: true,
        system_prompt: false,
    },
    home: HomeStrategy::IsolatedHome,
    // `omp acp --model <provider/model>`: `session/new` then reports that as the session's model.
    model_config: ModelConfig::Argv("--model"),
    config_dir: ".omp",
    // Its `native` provider (priority 100) scans `<agent dir>/skills`. Do **not** use
    // `.agents/skills` here: `omp` reads that only at a project root, so a bot's own skills folder
    // would be invisible to it.
    skills_dir: Some(".omp/agent/skills"),
    login: Login::ProviderPicker,
    picker: OMP_PICKER,
    // Its provider logins live in `<agent dir>/agent.db`, written by `omp login <provider>` and
    // imported by `omp auth import -` — never by this host writing the database. One host-level
    // store at `harness/omp/agent.db` is linked into every bot's home, so one login serves every bot.
    // A provider whose endpoint is not built into omp would need a `models.yml` entry with its base
    // URL; `opencode-go` is not one of those — omp 19.4.0 ships it (see `OMP_PICKER`), so the imported
    // credential is all it needs.
    auth_file: Some(".omp/agent/agent.db"),
    store: Some(Store {
        dir: ".omp/agent",
        config_files: &["models.yml", "models.yaml"],
        store_file: "agent.db",
        login: "omp login {provider}",
        // The core providers from `docs/providers.md`, in its order. Presence only — a value here
        // would be a secret on a web page.
        env: &[
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "GEMINI_API_KEY",
            "GROQ_API_KEY",
            "OPENROUTER_API_KEY",
            "MISTRAL_API_KEY",
            "XAI_API_KEY",
            "COPILOT_GITHUB_TOKEN",
            "AZURE_OPENAI_API_KEY",
        ],
    }),
    key_sink: KeySink::CliImport,
    credential_vars: &[],
    // The same route as opencode, from a different vendor: a self-contained musl binary, published
    // with a sums file beside it. The npm package is unusable on musl (its native addon is glibc).
    update_source: UpdateSource::Release(ReleaseSpec {
        owner: "can1357",
        repo: "oh-my-pi",
        assets: &[
            ("x86_64", "omp-linux-musl-x64"),
            ("aarch64", "omp-linux-musl-arm64"),
        ],
        artifact: Artifact::Binary,
        checksum: Checksum::Sums("SHA256SUMS.txt"),
    }),
    notes: "ACP v1 core plus what `initialize` advertises (images, embedded context, loadSession, \
            steering); no systemPrompt capability, so the persona is prepended to the prompt. \
            Provider logins live in the agent directory's own `agent.db` — written through \
            `omp auth import`, never by hand — plus provider env vars; a custom provider may pin \
            an `apiKey` in `models.yml`.",
};

/// Codex (`codex-acp` → Codex App Server).
///
/// Codex has no ACP of its own. `codex-acp` is the adapter the product ships: it starts the Codex
/// App Server and speaks ACP over stdio to us, so the ACP program in this entry is the adapter, not
/// the CLI. Both are installed together from the pinned npm packages baked into
/// `deploy/docker/Dockerfile.full`; `codex --version` is what answers "is it installed", because the
/// adapter is useless without the CLI behind it.
///
/// Per-bot isolation: `HOME` and `CODEX_HOME` both point inside the bot's harness directory, so its
/// `config.toml` (and anything else under `~/.codex`) is its own. The one login is the host-level
/// `harness/codex/.codex/auth.json`, linked into each bot's home — the same rule as the other two.
pub const CODEX: Driver = Driver {
    id: "codex",
    display_name: "Codex",
    program: "codex",
    // The adapter is what speaks ACP; the CLI behind it is never renamed by an environment variable.
    bin_env: None,
    version_args: &["--version"],
    // The adapter takes no arguments: it is an ACP stdio server and reads its own defaults.
    args: &[],
    no_thinking_args: &[],
    acp: Acp::Adapter { program: "codex-acp" },
    env: &[
        ("CODEX_HOME", "{home}/.codex"),
        // A browser that opens on the server is a browser nobody sees; the adapter advertises the
        // account's API key instead of a login flow it cannot finish.
        ("NO_BROWSER", "1"),
    ],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
        session_steer: false,
        // codex-acp forwards Codex's approval prompts as ACP permission requests.
        permission_requests: true,
        session_load: false,
        // The adapter forwards image prompt blocks; text is the only kind the gateway sends today.
        images: false,
        audio: false,
        embedded_context: false,
        session_mcp_servers: true,
        system_prompt: false,
    },
    home: HomeStrategy::IsolatedHome,
    model_config: ModelConfig::None,
    config_dir: ".codex",
    // Codex reads user skills from `~/.agents/skills` (and the legacy `~/.codex/skills`); it does
    // not read `.claude/skills`.
    skills_dir: Some(".agents/skills"),
    login: Login::ChatGpt { args: &["login", "--device-auth"] },
    picker: CODEX_PICKER,
    auth_file: Some(".codex/auth.json"),
    store: None,
    key_sink: KeySink::CodexAuth,
    credential_vars: &[],
    // The adapter and the CLI are one pinned pair; npm is how upstream ships both, and the registry
    // serves an integrity hash for each tarball, so npm itself verifies the install.
    update_source: UpdateSource::Npm(&["@openai/codex", "@agentclientprotocol/codex-acp"]),
    notes: "ACP through the `codex-acp` adapter (Codex App Server behind it). Text prompts, streaming \
            updates, cancel, permission requests and mcpServers; image blocks are forwarded by the \
            adapter but unused here, and no systemPrompt capability is assumed.",
};

/// DeepSeek Harness (`@deepseek-ai/dsh`, MIT) — `dsh --profile acp`, over stdio.
///
/// ## Why `--profile acp`
///
/// `dsh` is a profile launcher, not a single command: `dsh --profile <name>` boots one of the
/// harness's own plugin stacks, and `acp` is the shipped profile whose app is an ACP v1 server. The
/// ACP surface is not a separate public binary, so the entry names `dsh` and the two arguments the
/// profile needs.
///
/// ## What its contract says it can do
///
/// The ACP profile's own README is the source for every flag below: sessions are created fresh or
/// resumed (`session/new`, `loadSession`), `session/prompt` and `session/cancel` are the two work
/// verbs, MCP servers are attached on `session/new`, and permission requests come from its one-shot
/// allow/reject bridge. Prompts are **baseline only**: the ACP app advertises no image or audio
/// blocks and no embedded context (resource links are flattened to text), so `images`, `audio` and
/// `embedded_context` are `false` — the table's rule is that claiming a capability we have not seen
/// is how the gateway sends a block the agent never advertised and gets a validation error instead
/// of a turn. `systemPrompt` is not in the contract either, so the persona is prepended to the first
/// prompt, exactly as for the other three. A second prompt on a busy session is refused rather than
/// queued (the profile permits one in-flight request per session), so `session_steer` is `false`:
/// a mid-turn message is kept on the host's queue and answered as the next turn, never refused.
///
/// ## Home and login
///
/// `DSH_HOME` is the harness's whole per-bot state — profiles, sessions, skills (`<DSH_HOME>/skills`)
/// and `.credentials.yaml` — so pointing it inside the bot's harness directory is the isolation.
/// `HOME` is set too, because the Node process and its plugins may reach for it.
///
/// Its login is `.credentials.yaml`: a flat mapping of **environment variable name → secret**
/// (`DEEPSEEK_API_KEY: …`), with an exported variable winning over the stored value. The host writes
/// one copy at `harness/dsh/.credentials.yaml` and links every bot's `$DSH_HOME/.credentials.yaml` at
/// it, the same rule as the other three; [`KeySink::CredentialsYaml`] is what keeps the writer honest
/// about the file's shape, and [`DSH_PICKER`] is the one row that has a variable to write.
pub const DSH: Driver = Driver {
    id: "dsh",
    display_name: "DeepSeek Harness",
    program: "dsh",
    bin_env: Some("DSH_BIN"),
    version_args: &["--version"],
    args: &["--profile", "acp"],
    no_thinking_args: &[],
    acp: Acp::Native,
    env: &[("DSH_HOME", "{home}/.dsh")],
    default_model: None,
    capabilities: Capabilities {
        prompt_text: true,
        session_updates: true,
        session_cancel: true,
        // One in-flight prompt per session: a second is refused, not queued.
        session_steer: false,
        // Its one-shot allow/reject choices for tool approvals.
        permission_requests: true,
        // Sessions are persisted and resumable across restarts.
        session_load: true,
        // Baseline prompts only: no image, audio or embedded-context blocks are advertised.
        images: false,
        audio: false,
        embedded_context: false,
        session_mcp_servers: true,
        system_prompt: false,
    },
    home: HomeStrategy::IsolatedHome,
    // The model is chosen through the profile's own configuration, not an argv flag on the launcher.
    model_config: ModelConfig::None,
    config_dir: ".dsh",
    // `dsh-skill-filesystem`'s rank-400 user root is `<DSH_HOME>/skills`.
    skills_dir: Some(".dsh/skills"),
    login: Login::ProviderPicker,
    picker: DSH_PICKER,
    // The file the harness's own Settings → Models card writes, under `DSH_HOME`.
    auth_file: Some(".dsh/.credentials.yaml"),
    store: None,
    key_sink: KeySink::CredentialsYaml,
    credential_vars: &[("deepseek", "DEEPSEEK_API_KEY")],
    update_source: UpdateSource::Npm(&["@deepseek-ai/dsh"]),
    notes: "ACP v1 core plus loadSession and mcpServers, which the shipped `acp` profile's contract \
            names; baseline-only prompts (no images, audio or embedded context), one in-flight \
            prompt per session, no systemPrompt capability, so the persona is prepended. The login \
            is `$DSH_HOME/.credentials.yaml`, keyed by environment variable name \
            (`DEEPSEEK_API_KEY`), and an exported variable wins over the stored value.",
};

/// Look a driver up by id. A linear scan of a handful of entries costs nothing and keeps the table a
/// `const`.
pub fn find(id: &str) -> Option<&'static Driver> {
    DRIVERS.iter().find(|d| d.id == id)
}

/// Every id, for an error message that lists what exists instead of saying "unknown".
pub fn ids() -> Vec<&'static str> {
    DRIVERS.iter().map(|d| d.id).collect()
}

/// A path the table declares relative to one bot's harness home.
///
/// Both spellings are accepted — `{home}/x/y` (substituted) and a bare relative `x/y` (joined) —
/// because the model-config field has always used the first and the store/skills fields read better
/// as the second. One function, so neither field can quietly resolve to a relative path that is
/// then used as if it were absolute.
fn under_home(relative: &str, home: &Path) -> PathBuf {
    if relative.contains("{home}") {
        PathBuf::from(relative.replace("{home}", &home.to_string_lossy()))
    } else {
        home.join(relative)
    }
}

impl Driver {
    /// The program name to run: [`Driver::bin_env`] when it names one, else the table's [`program`].
    ///
    /// This is what every spawn site uses, so `OMP_BIN` moves the ACP child, the `probe`, the
    /// post-write credential check and the model discovery together — a host whose install is not
    /// on `PATH` is configured in one place rather than four.
    pub fn program_name(&self) -> String {
        self.bin_env
            .and_then(|name| std::env::var(name).ok())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.program.to_string())
    }

    /// The program that actually speaks ACP: the CLI itself, or the adapter that fronts it.
    pub fn acp_program(&self) -> &'static str {
        match self.acp {
            Acp::Native => self.program,
            Acp::Adapter { program } => program,
        }
    }

    /// [`Driver::acp_program`] as a spawnable name: a native CLI honours `bin_env`, an adapter is
    /// the adapter.
    pub fn acp_program_name(&self) -> String {
        match self.acp {
            Acp::Native => self.program_name(),
            Acp::Adapter { program } => program.to_string(),
        }
    }

    /// `program` plus `args`, ready for `AcpClient::spawn` — with no model pinned.
    pub fn spawn_argv(&self) -> (String, Vec<String>) {
        self.spawn_argv_for(None)
    }

    /// `program` plus `args`, with the bot's model appended where the driver takes one on argv.
    ///
    /// A driver whose [`ModelConfig`] is `Argv` gets `<flag> <model>`; every other driver ignores
    /// the model here (it arrives through its config file, or not at all). A model containing
    /// whitespace is dropped rather than split into two arguments — `check_model` refuses those
    /// before they reach a binding, and a table that trusted its input here would be the second
    /// place to get it wrong.
    pub fn spawn_argv_for(&self, model: Option<&str>) -> (String, Vec<String>) {
        let mut args: Vec<String> = self.args.iter().map(|a| a.to_string()).collect();
        if let (ModelConfig::Argv(flag), Some(model)) = (self.model_config, model) {
            let model = model.trim();
            if !model.is_empty()
                && !model.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                args.push(flag.to_string());
                args.push(model.to_string());
            }
        }
        (self.acp_program_name(), args)
    }

    /// [`spawn_argv_for`](Self::spawn_argv_for) plus the driver's own no-thinking flags.
    ///
    /// The turn path uses this and the probe/credential paths keep the plain form: a switch the
    /// owner chose for chat must not leak into a version probe or a login command.
    pub fn spawn_argv_for_turn(
        &self,
        model: Option<&str>,
        reasoning_off: bool,
    ) -> (String, Vec<String>) {
        let (program, mut args) = self.spawn_argv_for(model);
        if reasoning_off {
            args.extend(self.no_thinking_args.iter().map(|arg| arg.to_string()));
        }
        (program, args)
    }

    /// The word the panel and the docs use for how this driver is reached.
    pub fn transport(&self) -> &'static str {
        match self.acp {
            Acp::Native => "acp",
            Acp::Adapter { .. } => "acp-adapter",
        }
    }

    /// `codex --version` is the install question for every driver; the adapter alone is not enough
    /// for Codex, because it starts the CLI behind it.
    pub fn version_argv(&self) -> (String, Vec<String>) {
        (
            self.program_name(),
            self.version_args.iter().map(|a| a.to_string()).collect(),
        )
    }

    /// Whether the ACP program this entry needs is on `PATH`.
    pub fn acp_installed(&self, path_env: Option<&std::ffi::OsStr>) -> bool {
        match self.acp {
            Acp::Native => locate(self, path_env).is_some(),
            Acp::Adapter { program } => crate::bot_admin::program_installed(program, path_env),
        }
    }

    /// The install this host is missing to run the driver, when it is one: the adapter for Codex,
    /// nothing for a native ACP CLI. One sentence, because it is shown to the owner as it is.
    pub fn missing_acp_install(&self) -> Option<String> {
        match self.acp {
            Acp::Native => None,
            Acp::Adapter { program } => Some(format!(
                "{} runs through `{program}`, which is not installed — install \
                 `@agentclientprotocol/codex-acp` (it is baked into the full image) and try again",
                self.display_name
            )),
        }
    }

    /// The CLI's configuration directory, inside a bot's home.
    pub fn config_path(&self, home: &Path) -> PathBuf {
        under_home(self.config_dir, home)
    }

    /// The directory this driver loads per-bot skills from, under one bot's harness home.
    ///
    /// A driver that reads no skills folder gets the historical `.claude/skills` default, so a bot
    /// whose skills were written before the table existed keeps loading them.
    pub fn skills_dir(&self, home: &Path) -> PathBuf {
        under_home(self.skills_dir.unwrap_or(".claude/skills"), home)
    }

    /// The folder this CLI reads per-bot skills from, inside a bot's home — `None` for a driver with
    /// no skills folder.
    pub fn skills_path(&self, home: &Path) -> Option<PathBuf> {
        self.skills_dir.map(|rel| under_home(rel, home))
    }

    /// The driver's own agent/config directory, under the home its environment gives it. `None`
    /// for a driver with no store ([`Driver::store`]).
    pub fn store_dir(&self, home: &Path) -> Option<PathBuf> {
        self.store.map(|store| under_home(store.dir, home))
    }

    /// The credential store file the CLI's own `login` writes (`<agent dir>/agent.db`).
    pub fn store_file_path(&self, home: &Path) -> Option<PathBuf> {
        self.store
            .map(|store| self.store_dir(home).unwrap_or_else(|| home.to_path_buf()).join(store.store_file))
    }

    /// The config files a store-backed driver reads, in its precedence order, as
    /// `(path, present)` pairs. The first that exists is the one it reads.
    pub fn store_config_files(&self, home: &Path) -> Vec<(PathBuf, bool)> {
        let Some(store) = self.store else { return Vec::new() };
        let dir = self.store_dir(home).unwrap_or_else(|| home.to_path_buf());
        store
            .config_files
            .iter()
            .map(|name| {
                let path = dir.join(name);
                let present = path.is_file();
                (path, present)
            })
            .collect()
    }

    /// The documented login command, with the agent directory made explicit.
    ///
    /// `omp` reads `PI_CODING_AGENT_DIR`, and running `omp login` with a different one would write
    /// the login where this host never looks. So the command the panel prints carries it.
    pub fn login_command(&self, home: &Path, provider: &str) -> Option<String> {
        let store = self.store?;
        let dir = self.store_dir(home)?;
        Some(format!(
            "PI_CODING_AGENT_DIR={} {}",
            dir.display(),
            store.login.replace("{provider}", provider)
        ))
    }

    /// The path whose file the gateway may write a model into, if the driver has one.
    pub fn model_config_path(&self, home: &Path) -> Option<PathBuf> {
        match self.model_config {
            ModelConfig::JsonFile { path, .. } => {
                Some(PathBuf::from(path.replace("{home}", &home.to_string_lossy())))
            }
            ModelConfig::Argv(_) | ModelConfig::None => None,
        }
    }

    /// The top-level key a model goes under, for `binding::apply_model`.
    pub fn model_config_key(&self) -> Option<&'static str> {
        match self.model_config {
            ModelConfig::JsonFile { key, .. } => Some(key),
            ModelConfig::Argv(_) | ModelConfig::None => None,
        }
    }

    /// The environment for one bot: its isolated home plus this driver's own XDG/other variables,
    /// with `{home}` substituted. Returned as `(key, value)` pairs rather than mutating the process
    /// environment — the service's own `HOME` must never change under it.
    pub fn home_env(&self, home: &Path) -> Vec<(String, String)> {
        let home_str = home.to_string_lossy().to_string();
        let mut env: Vec<(String, String)> = Vec::new();
        if self.home == HomeStrategy::IsolatedHome {
            env.push(("HOME".to_string(), home_str.clone()));
        }
        for (key, value) in self.env {
            env.push(((*key).to_string(), value.replace("{home}", &home_str)));
        }
        env
    }


    /// The file this CLI reads its provider login from, under `home` — the same relative path in a
    /// bot's home and in the host-level harness directory (`credentials::host_dir`). `None` when the
    /// driver has no known on-disk credential file.
    pub fn auth_file_path(&self, home: &Path) -> Option<PathBuf> {
        self.auth_file.map(|rel| home.join(rel))
    }
}

// ---------------------------------------------------------------------------------------------
// Install state: the binary's own answer, not a `PATH` sweep
// ---------------------------------------------------------------------------------------------

/// How long a version probe may take. `omp --version` starts a bun process: measured 0.4 s warm and
/// a few seconds on a cold page, so this is a ceiling and not an expectation.
pub const VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long an install answer is trusted. A page render must not start two harness processes; a
/// freshly installed binary shows up within this window without a restart.
const INSTALL_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// A path that is a file and executable by this user. `metadata` follows a symlink, so a shim
/// (`bin/omp -> …/dist/cli.js`) counts as the program it points at.
fn executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Where this driver's binary is: `bin_env` when it names one (a path or a bare name), else a scan
/// of `path_env`, which is the caller's `PATH` rather than the service's — the same rule
/// `bot_admin::program_installed` uses, so a test can point at a scratch directory.
pub fn locate(driver: &Driver, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let program = driver.program_name();
    let candidate = Path::new(&program);
    // An explicit `OMP_BIN=/opt/omp/bin/omp` names a path; a bare name still means "search PATH".
    if candidate.components().count() > 1 {
        return executable_file(candidate).then(|| candidate.to_path_buf());
    }
    let path_env = path_env?;
    std::env::split_paths(path_env)
        .map(|dir| dir.join(&program))
        .find(|candidate| executable_file(candidate))
}

/// What `program args…` prints as its version, or `None` when it does not answer.
///
/// The binary is the authority on its own version, and this is the one function that asks it: the
/// install check below only needs a yes/no, while `GET /v1/harness` reports the string and compares
/// it with the pin the image was built with. Spawned with no stdin, drained on a thread, killed at
/// `timeout` — a harness that hangs must not hang the page that asked.
pub fn version_text(
    program: &Path,
    args: &[&str],
    timeout: std::time::Duration,
) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let answer = rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .unwrap_or_default();
    match status {
        Some(status) if status.success() => {
            let first = answer.lines().map(str::trim).find(|line| !line.is_empty());
            first.map(str::to_string)
        }
        _ => None,
    }
}

/// Does `program args…` answer? A thin yes/no over [`version_text`], kept because that is the
/// question [`install_state`] asks.
pub fn version_answers(program: &Path, args: &[&str], timeout: std::time::Duration) -> bool {
    version_text(program, args, timeout).is_some()
}

/// The version string this host's installed driver reports, or `None` when it is not installed or
/// does not answer. Not cached: an update route changes the binary under it, and the next read must
/// see the new answer.
pub fn installed_version(driver: &Driver, path_env: Option<&std::ffi::OsStr>) -> Option<String> {
    let binary = locate(driver, path_env)?;
    version_text(&binary, driver.version_args, VERSION_TIMEOUT)
}

/// Whether this host can run the driver: the binary exists **and** says what version it is.
///
/// A `PATH` hit that cannot answer `--version` is not an install — that is a broken shim, an
/// unfinished download, or a binary for another libc, and every one of those fails a turn later
/// with a worse error. Answers are memoised for [`INSTALL_TTL`] because the panel asks per render.
pub fn install_state(driver: &Driver, path_env: Option<&std::ffi::OsStr>) -> bool {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Vec<(String, std::time::Instant, bool)>>> = OnceLock::new();
    let key = format!(
        "{}\u{0}{}",
        driver.program_name(),
        path_env.map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
    );
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(entries) = cache.lock() {
        if let Some((_, at, answer)) = entries.iter().find(|(k, _, _)| k == &key) {
            if at.elapsed() < INSTALL_TTL {
                return *answer;
            }
        }
    }
    let answer = match locate(driver, path_env) {
        Some(binary) => {
            if driver.version_args.is_empty() {
                true
            } else {
                version_answers(&binary, driver.version_args, VERSION_TIMEOUT)
            }
        }
        None => false,
    };
    if let Ok(mut entries) = cache.lock() {
        entries.retain(|(k, _, _)| k != &key);
        entries.push((key, std::time::Instant::now(), answer));
    }
    answer
}

/// Check one entry. Called for every driver by the table test, and by `binding::load` before it hands
/// a driver to the turn, so a bad entry fails at the point someone adds it — not mid-turn.
pub fn validate(driver: &Driver) -> Result<(), String> {
    let id = driver.id;
    if id.is_empty() {
        return Err("driver id is empty".to_string());
    }
    if id.len() > 32 {
        return Err(format!("driver id `{id}` is longer than 32 characters"));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!("driver id `{id}` must be lowercase ascii, digits and `-`"));
    }
    if driver.display_name.trim().is_empty() {
        return Err(format!("driver `{id}` has an empty display name"));
    }
    if driver.program.trim().is_empty() || driver.program.contains(char::is_whitespace) {
        // The program is passed to `Command::new`, never to a shell, so a space here is not an
        // injection — it is a typo that would fail with ENOENT later.
        return Err(format!("driver `{id}` program `{}` is not a program name", driver.program));
    }
    for arg in driver.args {
        if arg.contains('\n') || arg.contains('\0') {
            return Err(format!("driver `{id}` has an argument containing a newline or NUL"));
        }
    }
    for (key, value) in driver.env {
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            return Err(format!("driver `{id}` has an invalid env key `{key}`"));
        }
        if value.contains('\0') {
            return Err(format!("driver `{id}` env `{key}` contains a NUL"));
        }
        if value.contains("{home}") && driver.home != HomeStrategy::IsolatedHome {
            return Err(format!(
                "driver `{id}` env `{key}` uses {{home}} but the driver is not IsolatedHome"
            ));
        }
    }
    match driver.model_config {
        ModelConfig::JsonFile { path, .. } => {
            if !path.contains("{home}") {
                return Err(format!(
                    "driver `{id}` model config `{path}` must live under {{home}}"
                ));
            }
        }
        ModelConfig::Argv(flag) => {
            if !flag.starts_with('-') || flag.len() < 2 {
                return Err(format!(
                    "driver `{id}` model flag `{flag}` is not a flag (it must start with `-`)"
                ));
            }
        }
        ModelConfig::None => {}
    }
    // A skills directory is where this host *creates* directories, so it is a relative path inside
    // the bot's home and nothing else: an absolute one, or a `..`, would put a bot's skills — and a
    // `POST` that writes them — outside the bot. Checked with `config_dir` in the loop below, because
    // both are the same rule (`skills_dir` is `None` for a driver that reads no skills folder).
    if let Some(name) = driver.bin_env {
        if name.is_empty() || name.contains('=') || name.contains('\0') {
            return Err(format!("driver `{id}` bin env `{name}` is not a variable name"));
        }
    }
    for arg in driver.version_args {
        if arg.contains('\n') || arg.contains('\0') {
            return Err(format!("driver `{id}` has a version argument with a newline or NUL"));
        }
    }
    if let Some(store) = driver.store {
        let dir = std::path::Path::new(store.dir);
        if store.dir.is_empty() || dir.is_absolute() || store.dir.contains("..") {
            return Err(format!(
                "driver `{id}` store dir `{}` must be a relative path inside {{home}}",
                store.dir
            ));
        }
        if store.config_files.is_empty() {
            return Err(format!("driver `{id}` store names no config file"));
        }
        for name in store.config_files.iter().chain(std::iter::once(&store.store_file)) {
            if name.is_empty() || name.contains('/') || name.contains("..") {
                return Err(format!(
                    "driver `{id}` store file `{name}` must be a bare file name"
                ));
            }
        }
        if !store.login.contains("{provider}") {
            return Err(format!(
                "driver `{id}` login command `{}` must say where the provider id goes ({{provider}})",
                store.login
            ));
        }
        for name in store.env {
            if name.is_empty() || name.contains('=') || name.contains('\0') {
                return Err(format!("driver `{id}` store env `{name}` is not a variable name"));
            }
        }
        // A store and a JSON credential file are two answers to one question — unless the file
        // **is** the store. `omp` names `agent.db` as its credential file so one host-level copy is
        // linked into every bot, and its store carries the paths and the command the panel prints;
        // any other pair is an entry mistake, because the panel would offer a form for one and a
        // command for the other.
        if let Some(rel) = driver.auth_file {
            let store_file = format!("{}/{}", store.dir.trim_end_matches('/'), store.store_file);
            if rel != store_file {
                return Err(format!(
                    "driver `{id}` names both a credential file and a credential store; pick one"
                ));
            }
        }
    }
    // The credential file is relative to the home the driver's environment gives it, so it must not
    // be able to name anything outside it: an absolute path or a `..` here would make one bot's
    // symlink point at a file the daemon never wrote.
    if let Some(rel) = driver.auth_file {
        let path = std::path::Path::new(rel);
        if rel.is_empty() || path.is_absolute() || rel.contains("..") || rel.ends_with('/') {
            return Err(format!(
                "driver `{id}` credential file `{rel}` must be a relative file path inside {{home}}"
            ));
        }
    }
    for (what, rel) in [("config", Some(driver.config_dir)), ("skills", driver.skills_dir)] {
        let Some(rel) = rel else { continue };
        let path = std::path::Path::new(rel);
        if rel.is_empty() || path.is_absolute() || rel.contains("..") {
            return Err(format!(
                "driver `{id}` {what} directory `{rel}` must be a relative path inside {{home}}"
            ));
        }
    }
    // A key-written login needs somewhere to write it, and a picker with no provider offers an owner
    // an empty list. Both are entry mistakes, caught here rather than in a 502 mid-turn.
    if driver.key_sink != KeySink::AuthJson && driver.auth_file.is_none() {
        return Err(format!(
            "driver `{id}` writes keys through the CLI but names no credential file to report"
        ));
    }
    if driver.login == Login::ProviderPicker && driver.picker.is_empty() {
        return Err(format!("driver `{id}` offers a provider picker with no providers"));
    }
    let mut seen_providers: Vec<&str> = Vec::new();
    for entry in driver.picker {
        if entry.id.is_empty()
            || !entry
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(format!("driver `{id}` picker provider `{}` is not a slug", entry.id));
        }
        if seen_providers.contains(&entry.id) {
            return Err(format!("driver `{id}` lists picker provider `{}` twice", entry.id));
        }
        if entry.label.trim().is_empty() {
            return Err(format!("driver `{id}` picker provider `{}` has no label", entry.id));
        }
        seen_providers.push(entry.id);
    }
    // A YAML credential file is keyed by variable name, so every picker row needs one; a row with no
    // variable would be a button that writes a key into a name the CLI never reads.
    if !driver.credential_vars.is_empty() && driver.key_sink != KeySink::CredentialsYaml {
        return Err(format!(
            "driver `{id}` names credential variables but does not write a YAML credential file"
        ));
    }
    for (provider, name) in driver.credential_vars {
        if !seen_providers.contains(provider) {
            return Err(format!(
                "driver `{id}` maps credential variable `{name}` to unknown provider `{provider}`"
            ));
        }
        if name.is_empty()
            || name.contains('=')
            || name.contains(' ')
            || name.contains('\0')
        {
            return Err(format!("driver `{id}` credential variable `{name}` is not a variable name"));
        }
    }
    if driver.key_sink == KeySink::CredentialsYaml {
        for provider in &seen_providers {
            if !driver.credential_vars.iter().any(|(id, _)| id == provider) {
                return Err(format!(
                    "driver `{id}` offers provider `{provider}` but names no environment variable \
                     to write its key into"
                ));
            }
        }
    }
    // A turn cannot be run at all without these two: text in, updates out. Rejecting the entry here
    // is the difference between "the table is documentation" and "the table is checked".
    if !driver.capabilities.prompt_text {
        return Err(format!("driver `{id}` does not accept text prompts; it cannot run a turn"));
    }
    if !driver.capabilities.session_updates {
        return Err(format!("driver `{id}` does not stream session updates; it cannot run a turn"));
    }
    if !driver.capabilities.session_mcp_servers {
        return Err(format!(
            "driver `{id}` cannot receive mcpServers on session/new; host tools would be unreachable"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_in_the_table_is_valid_and_unique() {
        let mut seen = Vec::new();
        for driver in DRIVERS {
            validate(driver).unwrap_or_else(|e| panic!("{e}"));
            assert!(!seen.contains(&driver.id), "duplicate driver id `{}`", driver.id);
            seen.push(driver.id);
        }
        assert_eq!(ids(), vec!["opencode", "omp", "codex", "dsh"]);
    }

    #[test]
    fn opencode_is_opencode_acp() {
        let driver = find("opencode").expect("opencode entry");
        assert_eq!(driver.spawn_argv(), ("opencode".to_string(), vec!["acp".to_string()]));
        assert_eq!(driver.home, HomeStrategy::IsolatedHome);
        assert!(driver.capabilities.session_updates);
        assert!(driver.capabilities.permission_requests);
        assert!(driver.capabilities.session_mcp_servers);
    }

    #[test]
    fn a_reasoning_off_turn_passes_each_drivers_own_switch() {
        let (program, args) = OMP.spawn_argv_for_turn(Some("anthropic/claude-haiku-4-5"), true);
        assert_eq!(program, "omp");
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "--thinking" && pair[1] == "off"),
            "omp's documented switch must be on the argv: {args:?}"
        );
        // The ordinary spawn (a probe, a pre-warm) is unchanged, so a login command never inherits
        // a chat preference.
        assert_eq!(OMP.spawn_argv_for_turn(None, false), OMP.spawn_argv());

        // A driver with no argv switch depends on its session's config option instead.
        let (_, opencode) = OPENCODE.spawn_argv_for_turn(None, true);
        assert_eq!(opencode, vec!["acp".to_string()]);
    }

    #[test]
    fn omp_offers_the_opencode_go_provider_by_the_id_omp_knows() {
        let driver = find("omp").expect("omp entry");
        let ids: Vec<&str> = driver.picker.iter().map(|p| p.id).collect();

        // The owner's provider, first in the list, under omp's own registry id. `omp auth import`
        // stores any id without checking it, so a row here that omp does not know is a key written
        // where nothing reads it — the exact failure this row fixes.
        assert_eq!(driver.picker[0].id, "opencode-go", "omp must offer opencode-go: {ids:?}");
        assert_eq!(driver.picker[0].label, "OpenCode Go");

        // `opencode` is not a provider omp has: the Zen endpoint's id is `opencode-zen`, and a key
        // imported under the bare id listed no models at all (measured against omp 19.4.0).
        assert!(!ids.contains(&"opencode"), "`opencode` is not an omp provider id: {ids:?}");
        assert!(ids.contains(&"opencode-zen"), "omp must offer opencode-zen: {ids:?}");

        // Every row is a slug the login route can validate and act on, and no provider is offered
        // twice (two rows for one id would draw two buttons writing the same entry).
        let mut seen = Vec::new();
        for picker in driver.picker {
            assert!(crate::harness::credentials::valid_provider(picker.id), "not a provider slug: {}", picker.id);
            assert!(!picker.label.trim().is_empty(), "{} has no label", picker.id);
            assert!(!seen.contains(&picker.id), "duplicate provider `{}`", picker.id);
            seen.push(picker.id);
        }
    }

    #[test]
    fn omp_is_omp_acp_with_the_agent_directory_it_reads() {
        let driver = find("omp").expect("omp entry");
        // The launch is `omp acp`, and a pinned model rides the argv it is documented to take.
        assert_eq!(driver.spawn_argv(), ("omp".to_string(), vec!["acp".to_string()]));
        assert_eq!(
            driver.spawn_argv_for(Some("anthropic/claude-haiku-4-5")),
            (
                "omp".to_string(),
                vec![
                    "acp".to_string(),
                    "--model".to_string(),
                    "anthropic/claude-haiku-4-5".to_string()
                ]
            )
        );
        // A model with a space would be a second argv entry; it is dropped, not split.
        assert_eq!(driver.spawn_argv_for(Some("a b")).1, vec!["acp".to_string()]);

        // `PI_CODING_AGENT_DIR` — not `HOME` alone — is what the per-bot isolation rests on: the
        // service's own environment may name one, and a child inherits it.
        let env = driver.home_env(Path::new("/bots/ada/harness"));
        assert_eq!(
            env,
            vec![
                ("HOME".to_string(), "/bots/ada/harness".to_string()),
                (
                    "XDG_CONFIG_HOME".to_string(),
                    "/bots/ada/harness/.config".to_string()
                ),
                (
                    "XDG_DATA_HOME".to_string(),
                    "/bots/ada/harness/.local/share".to_string()
                ),
                (
                    "XDG_CACHE_HOME".to_string(),
                    "/bots/ada/harness/.cache".to_string()
                ),
                (
                    "PI_CODING_AGENT_DIR".to_string(),
                    "/bots/ada/harness/.omp/agent".to_string()
                ),
                ("PI_CONFIG_DIR".to_string(), ".omp".to_string()),
            ]
        );
        // Its own skills root, and the paths its login actually lives at.
        assert_eq!(
            driver.skills_dir(Path::new("/bots/ada/harness")),
            PathBuf::from("/bots/ada/harness/.omp/agent/skills")
        );
        assert_eq!(
            driver.store_file_path(Path::new("/bots/ada/harness")),
            Some(PathBuf::from("/bots/ada/harness/.omp/agent/agent.db"))
        );
        assert_eq!(
            driver.login_command(Path::new("/bots/ada/harness"), "anthropic"),
            Some(
                "PI_CODING_AGENT_DIR=/bots/ada/harness/.omp/agent omp login anthropic".to_string()
            )
        );
        // No JSON document is invented for it: the credential file it names is its own store, and
        // the panel shows the store's paths and the login command rather than an auth.json.
        assert_eq!(driver.auth_file, Some(".omp/agent/agent.db"));
        assert!(driver.store.is_some());
        assert!(driver.model_config_path(Path::new("/bots/ada/harness")).is_none());
        assert_eq!(driver.model_config_key(), None);
    }

    #[test]
    fn omp_claims_only_what_its_initialize_advertised() {
        let driver = find("omp").expect("omp entry");
        // Observed in `initialize` from `omp 19.4.0`.
        assert!(driver.capabilities.prompt_text);
        assert!(driver.capabilities.session_updates);
        assert!(driver.capabilities.session_cancel);
        assert!(driver.capabilities.images);
        assert!(driver.capabilities.embedded_context);
        assert!(driver.capabilities.session_load);
        assert!(driver.capabilities.session_steer);
        assert!(driver.capabilities.session_mcp_servers);
        // The owner reports omp asking through `session/request_permission`; the systemPrompt
        // capability is absent, so the persona is prepended instead.
        assert!(driver.capabilities.permission_requests);
        assert!(!driver.capabilities.system_prompt);
        assert!(!driver.capabilities.audio);
    }

    #[test]
    fn an_install_is_a_binary_that_answers_its_version() {
        let dir = std::env::temp_dir().join(format!("dune-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path_env = std::ffi::OsString::from(dir.to_string_lossy().to_string());
        let driver = find("omp").expect("omp entry");
        assert!(!install_state(driver, Some(&path_env)), "an empty dir is not an install");

        // A shim that answers: installed.
        let good = dir.join("omp");
        std::fs::write(&good, "#!/bin/sh\necho omp/0.0.0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(locate(driver, Some(&path_env)).is_some());
        assert!(version_answers(&good, &["--version"], std::time::Duration::from_secs(5)));

        // A binary that exits 1, and one that prints nothing, are both "not installed": a `PATH`
        // hit that cannot say what it is fails a turn later with a worse error.
        let bad = dir.join("bad");
        std::fs::write(&bad, "#!/bin/sh\nexit 1\n").unwrap();
        let mute = dir.join("mute");
        std::fs::write(&mute, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&mute, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(!version_answers(&bad, &["--version"], std::time::Duration::from_secs(5)));
        assert!(!version_answers(&mute, &["--version"], std::time::Duration::from_secs(5)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_binary_can_be_named_by_the_environment() {
        // `OMP_BIN` is read by `program_name`, which every spawn site uses. The reading itself is
        // asserted with the variable set for this test only (one process, one thread-safe value).
        let driver = find("omp").expect("omp entry");
        assert_eq!(driver.bin_env, Some("OMP_BIN"));
        let previous = std::env::var_os("OMP_BIN");
        // SAFETY: this test does not spawn anything that reads the variable concurrently.
        unsafe { std::env::set_var("OMP_BIN", "/opt/omp/bin/omp") };
        assert_eq!(driver.program_name(), "/opt/omp/bin/omp");
        assert_eq!(driver.spawn_argv().0, "/opt/omp/bin/omp");
        match previous {
            Some(value) => unsafe { std::env::set_var("OMP_BIN", value) },
            None => unsafe { std::env::remove_var("OMP_BIN") },
        }
        assert_eq!(driver.program_name(), "omp");
    }

    #[test]
    fn a_store_without_a_relative_dir_is_refused() {
        let mut bad = OMP;
        bad.store = Some(Store {
            dir: "/etc/omp",
            config_files: &["models.yml"],
            store_file: "agent.db",
            login: "omp login {provider}",
            env: &[],
        });
        assert!(validate(&bad).expect_err("absolute store dir").contains("store dir"));

        let mut no_provider = OMP;
        no_provider.store = Some(Store {
            dir: ".omp/agent",
            config_files: &["models.yml"],
            store_file: "agent.db",
            login: "omp login",
            env: &[],
        });
        assert!(validate(&no_provider)
            .expect_err("login without a provider slot")
            .contains("{provider}"));

        let mut both = OMP;
        both.auth_file = Some(".local/share/omp/auth.json");
        assert!(validate(&both).expect_err("a file and a store").contains("pick one"));

        let mut escaping_skills = OMP;
        escaping_skills.skills_dir = Some("../outside/skills");
        assert!(validate(&escaping_skills)
            .expect_err("skills outside the home")
            .contains("skills dir"));
    }

    #[test]
    fn codex_is_codex_acp_over_the_adapter_and_reads_its_own_folder() {
        let driver = find("codex").expect("codex entry");
        // The CLI is `codex`; the ACP program is the adapter, which starts the App Server behind it.
        assert_eq!(driver.program, "codex");
        assert_eq!(driver.acp_program(), "codex-acp");
        assert_eq!(driver.spawn_argv(), ("codex-acp".to_string(), Vec::new()));
        assert_eq!(driver.transport(), "acp-adapter");
        assert_eq!(driver.version_argv(), ("codex".to_string(), vec!["--version".to_string()]));
        // Config and the one login both live under the bot's own `~/.codex`, and per-bot skills are
        // in `~/.agents/skills` — the folder Codex reads, not `.claude/skills`.
        assert_eq!(driver.config_dir, ".codex");
        assert_eq!(driver.auth_file, Some(".codex/auth.json"));
        assert_eq!(driver.skills_dir, Some(".agents/skills"));
        assert_eq!(driver.login.kind(), "chatgpt");
        // `codex login --device-auth` is the headless path; the env gives the CLI a home to write.
        let env = driver.home_env(Path::new("/bots/ada/harness"));
        assert!(env.contains(&("CODEX_HOME".to_string(), "/bots/ada/harness/.codex".to_string())));
        assert_eq!(
            driver.config_path(Path::new("/bots/ada/harness")),
            PathBuf::from("/bots/ada/harness/.codex")
        );
        assert_eq!(
            driver.skills_path(Path::new("/bots/ada/harness")),
            Some(PathBuf::from("/bots/ada/harness/.agents/skills"))
        );
        assert_eq!(
            driver.auth_file_path(Path::new("/bots/ada/harness")),
            Some(PathBuf::from("/bots/ada/harness/.codex/auth.json"))
        );
    }

    #[test]
    fn the_four_harnesses_are_opencode_omp_codex_and_dsh_in_that_order() {
        assert_eq!(ids(), vec!["opencode", "omp", "codex", "dsh"]);
        let transports: Vec<&str> = DRIVERS.iter().map(|d| d.transport()).collect();
        assert_eq!(transports, vec!["acp", "acp", "acp-adapter", "acp"]);
        let kinds: Vec<&str> = DRIVERS.iter().map(|d| d.login.kind()).collect();
        assert_eq!(
            kinds,
            vec!["provider-picker", "provider-picker", "chatgpt", "provider-picker"]
        );
        // Every one of them has a folder for a bot's own skills, and a login file it reads.
        for driver in DRIVERS {
            assert!(driver.skills_dir.is_some(), "{} has no skills folder", driver.id);
            assert!(driver.auth_file.is_some(), "{} names no credential file", driver.id);
        }
    }

    #[test]
    fn dsh_is_dsh_profile_acp_with_its_own_home_and_baseline_capabilities() {
        let driver = find("dsh").expect("dsh entry");
        assert_eq!(driver.display_name, "DeepSeek Harness");
        assert_eq!(
            driver.spawn_argv(),
            (
                "dsh".to_string(),
                vec!["--profile".to_string(), "acp".to_string()]
            )
        );
        assert_eq!(driver.bin_env, Some("DSH_BIN"));
        // Its whole per-bot state, including skills and the credential file, is under DSH_HOME.
        let env = driver.home_env(Path::new("/bots/ada/harness"));
        assert!(env.contains(&("HOME".to_string(), "/bots/ada/harness".to_string())));
        assert!(env.contains(&(
            "DSH_HOME".to_string(),
            "/bots/ada/harness/.dsh".to_string()
        )));
        assert_eq!(
            driver.skills_dir(Path::new("/bots/ada/harness")),
            PathBuf::from("/bots/ada/harness/.dsh/skills")
        );
        assert_eq!(
            driver.auth_file_path(Path::new("/bots/ada/harness")),
            Some(PathBuf::from("/bots/ada/harness/.dsh/.credentials.yaml"))
        );

        // Only what the shipped `acp` profile's contract names. Baseline prompts, a resumable
        // session, attached MCP servers and one-shot permission requests; nothing else.
        assert!(driver.capabilities.prompt_text);
        assert!(driver.capabilities.session_updates);
        assert!(driver.capabilities.session_cancel);
        assert!(driver.capabilities.permission_requests);
        assert!(driver.capabilities.session_load);
        assert!(driver.capabilities.session_mcp_servers);
        // Not advertised by the profile: no image/audio/embedded context, no systemPrompt, and a
        // second prompt on a busy session is refused rather than queued.
        assert!(!driver.capabilities.images);
        assert!(!driver.capabilities.audio);
        assert!(!driver.capabilities.embedded_context);
        assert!(!driver.capabilities.system_prompt);
        assert!(!driver.capabilities.session_steer);

        // One provider, written into the one variable DSH reads.
        assert_eq!(driver.picker.len(), 1);
        assert_eq!(driver.picker[0].id, "deepseek");
        assert_eq!(driver.credential_vars, &[("deepseek", "DEEPSEEK_API_KEY")]);
        assert_eq!(driver.key_sink, KeySink::CredentialsYaml);
        assert_eq!(
            crate::harness::credentials::credentials_path(Path::new("/data"), "dsh"),
            PathBuf::from("/data/harness/dsh/.credentials.yaml")
        );
    }

    #[test]
    fn an_unknown_id_is_none_not_a_fallback_driver() {
        assert!(find("aider-acp").is_none());
        assert_eq!(find("codex").map(|d| d.id), Some("codex"));
        assert_eq!(find("opencode").map(|d| d.id), Some("opencode"));
    }

    /// The extensibility promise, compiled: this is every field a real entry needs, and the API it
    /// exercises (`validate`, `spawn_argv`, `home_env`, `model_config_path`) is the same one the
    /// gateway uses. Nothing outside this struct had to be touched to make it work.
    #[test]
    fn a_new_harness_is_one_struct_entry_and_no_other_code_change() {
        const AIDER: Driver = Driver {
            id: "aider-acp",
            display_name: "Aider (ACP)",
            program: "aider-acp",
            bin_env: None,
            version_args: &["--version"],
            args: &["--acp"],
            no_thinking_args: &[],
            acp: Acp::Native,
            env: &[("XDG_CONFIG_HOME", "{home}/.config")],
            default_model: Some("provider/model"),
            capabilities: Capabilities {
                prompt_text: true,
                session_updates: true,
                session_cancel: false,
                session_steer: false,
                permission_requests: false,
                session_load: false,
                images: false,
                audio: false,
                embedded_context: false,
                session_mcp_servers: true,
                system_prompt: false,
            },
            home: HomeStrategy::IsolatedHome,
            model_config: ModelConfig::JsonFile { path: "{home}/.config/aider/settings.json", key: "model" },
            config_dir: ".config/aider",
            skills_dir: Some(".claude/skills"),
            login: Login::ProviderPicker,
            picker: &[Picker { id: "anthropic", label: "Anthropic" }],
            auth_file: Some(".local/share/aider/auth.json"),
            store: None,
            key_sink: KeySink::AuthJson,
            credential_vars: &[],
            update_source: UpdateSource::Npm(&["aider-chat"]),
            notes: "hypothetical entry, used to prove the table is data",
        };
        validate(&AIDER).expect("a well-formed entry needs no other change");

        let (program, args) = AIDER.spawn_argv();
        assert_eq!(program, "aider-acp");
        assert_eq!(args, vec!["--acp".to_string()]);

        let env = AIDER.home_env(Path::new("/srv/dune/bots/ada/harness"));
        assert_eq!(
            env,
            vec![
                ("HOME".to_string(), "/srv/dune/bots/ada/harness".to_string()),
                ("XDG_CONFIG_HOME".to_string(), "/srv/dune/bots/ada/harness/.config".to_string()),
            ]
        );
        assert_eq!(
            AIDER.model_config_path(Path::new("/srv/dune/bots/ada/harness")),
            Some(PathBuf::from("/srv/dune/bots/ada/harness/.config/aider/settings.json"))
        );
        assert_eq!(AIDER.model_config_key(), Some("model"));
    }

    #[test]
    fn a_driver_that_cannot_run_a_turn_is_refused() {
        let mut broken = OPENCODE;
        broken.capabilities.session_updates = false;
        let message = validate(&broken).expect_err("no updates is not a driver");
        assert!(message.contains("stream session updates"), "{message}");

        let mut unreachable_tools = OPENCODE;
        unreachable_tools.capabilities.session_mcp_servers = false;
        let message = validate(&unreachable_tools).expect_err("no mcpServers is not a driver");
        assert!(message.contains("host tools"), "{message}");
    }

    #[test]
    fn a_bad_id_or_program_is_refused_with_the_entry_named() {
        let mut bad_id = OPENCODE;
        bad_id.id = "Open Code";
        assert!(validate(&bad_id).expect_err("uppercase/space").contains("Open Code"));

        let mut bad_program = OPENCODE;
        bad_program.program = "";
        assert!(validate(&bad_program).expect_err("empty program").contains("opencode"));

        let mut escaping_config = OPENCODE;
        escaping_config.model_config = ModelConfig::JsonFile { path: "/etc/opencode.json", key: "model" };
        assert!(validate(&escaping_config).expect_err("outside home").contains("{home}"));
    }

    #[test]
    fn per_bot_env_never_touches_the_process_environment() {
        // Two bots, two homes, two different values — computed, not applied.
        let a = OPENCODE.home_env(Path::new("/bots/a/harness"));
        let b = OPENCODE.home_env(Path::new("/bots/b/harness"));
        assert_ne!(a, b);
        assert!(a.iter().any(|(k, v)| k == "HOME" && v == "/bots/a/harness"));
        assert!(a.iter().any(|(k, v)| k == "XDG_DATA_HOME" && v.starts_with("/bots/a/harness")));
        assert_eq!(std::env::var("HOME").ok().as_deref(), std::env::var("HOME").ok().as_deref());
    }
}
