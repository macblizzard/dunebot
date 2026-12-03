//! The block catalogue, the validator's field-level door, and the layout recipes.
//!
//! `docs/BLOCKS.md` is the contract a bot writes against; this module turns the *list* half of it
//! into data the host serves, so a bot (or an app) can read what this build draws instead of
//! guessing from prose:
//!
//! ```text
//! GET  /v1/blocks/catalog            -> the catalogue: one entry per block kind
//! POST /v1/blocks/validate {blocks}  -> {ok, problems: [{path, kind, field, message}]}
//! GET  /v1/blocks/recipes            -> the layout recipes that ship with this host
//! GET  /v1/blocks/recipes/{name}     -> one recipe: {name, for, blocks}
//! ```
//!
//! ## One validator, two doors
//!
//! [`validate_card`] is the whole of it: the document checks (a list of 1-60 objects), then
//! [`crate::cards::check_block`] for every block, which consults [`entry`] for the kind and the
//! fields that kind cannot be without and then holds the per-type rules, caps, choices and the
//! formula grammar. `cards::validate_blocks` — the gate every card file passes through before a
//! surface draws it — calls this function, and `POST /v1/blocks/validate` calls the same one. There
//! is no second schema to drift.
//!
//! The one thing this module adds to the sentence is *structure*: a [`Problem`] carries the
//! sentence (`message`) and, beside it, the path to the field, the block kind and the field name —
//! so an app can mark the input that failed instead of printing a paragraph.
//!
//! ## Why the catalogue is embedded
//!
//! A deployed `duned` is one binary with no source checkout beside it (`include_str!`, like every
//! other asset). The catalogue ships inside the binary and is parsed once.
//!
//! ## Recipes
//!
//! A recipe is a *starting point*: a named layout — a monthly report, a dashboard, a tracker — as
//! a full `blocks` array that validates clean. The `agent-blocks` skill tells a bot what each one
//! is for. They are data, not code: adding one is a JSON file in `assets/blocks/recipes/` and a row
//! in [`RECIPES`].

use crate::routes::{require_device, AppState};
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};

type Fail = (StatusCode, Json<Value>);

/// The catalogue, byte for byte as it ships. `GET /v1/blocks/catalog` serves these bytes parsed;
/// [`catalogue`] parses them once for the validator.
pub const CATALOGUE_JSON: &str = include_str!("../assets/blocks/catalog.json");

/// Every shipped recipe, by name, embedded in the binary. The name in the tuple *is* the file's
/// name: a test holds this list and the directory to each other, so a new recipe that is not added
/// here (and therefore not served) fails rather than going quiet.
const RECIPES: &[(&str, &str)] = &[
    (
        "checklist-plan",
        include_str!("../assets/blocks/recipes/checklist-plan.json"),
    ),
    (
        "comparison-table",
        include_str!("../assets/blocks/recipes/comparison-table.json"),
    ),
    (
        "dashboard",
        include_str!("../assets/blocks/recipes/dashboard.json"),
    ),
    (
        "monthly-report",
        include_str!("../assets/blocks/recipes/monthly-report.json"),
    ),
    (
        "timeline-itinerary",
        include_str!("../assets/blocks/recipes/timeline-itinerary.json"),
    ),
    (
        "tracker",
        include_str!("../assets/blocks/recipes/tracker.json"),
    ),
];

/// One refusal, in both shapes a caller needs: the sentence a bot fixes against, and the address of
/// the field the sentence is about.
///
/// `path` walks the document (`1.children[0].title`), `kind` is the block type that broke a rule
/// (`chart`), `field` is the field name the rule is about (`series`), and `message` is the whole
/// sentence — `block 1 series is missing`. The sentence is the contract the bot reads; the three
/// fields are for a caller that wants to point at the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub kind: String,
    pub field: String,
    pub message: String,
}

impl Problem {
    /// A refusal about the block list itself, which has no block index: `blocks holds 0 entries; …`.
    pub fn document(why: impl std::fmt::Display) -> Problem {
        Problem {
            path: "blocks".to_string(),
            kind: String::new(),
            field: "blocks".to_string(),
            message: format!("blocks {why}"),
        }
    }

    /// A refusal about one named field, where the sentence does not spell the field out as a path
    /// (`block 0 is \`chart\` with no \`series\``). `path` is the block's path; the address becomes
    /// `<index>.<field>`.
    pub fn about(path: &str, field: &str, message: impl Into<String>) -> Problem {
        let index = path
            .trim()
            .trim_start_matches("block ")
            .trim()
            .replace(' ', ".");
        Problem {
            path: if field.is_empty() {
                index
            } else {
                format!("{index}.{field}")
            },
            kind: String::new(),
            field: field.to_string(),
            message: message.into(),
        }
    }

    /// The kind of the block this refusal is about. Set where the block is known; an inner block's
    /// own kind wins, because the walk already attached it.
    pub fn with_kind(mut self, kind: &str) -> Problem {
        if self.kind.is_empty() {
            self.kind = kind.to_string();
        }
        self
    }

    pub fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "kind": self.kind,
            "field": self.field,
            "message": self.message,
        })
    }
}

/// Every sentence in `docs/BLOCKS.md` is `<block> [<field path>] <rule>` — the path first, the rule
/// second — so the structure is read back off the sentence rather than threaded through sixty call
/// sites that would each have to remember to pass it. That is the one place the sentence is
/// trusted, and it is trusted only for the part a reader can point at.
///
/// ```text
/// "block 3 series[0].data[2] is not a finite number"  -> path "3.series[0].data[2]", field "data"
/// "block 0 children[1] title is 240 characters; …"    -> path "0.children[1].title",    field "title"
/// "block 0 `url` is missing"                          -> path "0.url",                  field "url"
/// "block 0 is not a block object but a string"        -> path "0",                      field ""
/// ```
impl From<String> for Problem {
    fn from(message: String) -> Problem {
        let (path, field) = address(&message);
        Problem {
            path,
            kind: String::new(),
            field,
            message,
        }
    }
}

impl From<&str> for Problem {
    fn from(message: &str) -> Problem {
        Problem::from(message.to_string())
    }
}

/// The words a sentence uses where a field name could stand. A token made of path characters is a
/// step in the path; these are the sentence continuing, and none of them is a field in
/// `docs/BLOCKS.md` (a field carrying a `.` or `[` is a path regardless, which is what keeps
/// `nodes[0].holds` a field even though `holds` is also a word here).
const SENTENCE_WORDS: &[&str] = &[
    "is", "are", "has", "have", "names", "nests", "must", "holds", "carries", "calls", "needs",
    "goes", "cannot",
];

/// `"block 12 children[0] title is …"` → (`"12.children[0].title"`, `"title"`).
fn address(message: &str) -> (String, String) {
    let Some(rest) = message.strip_prefix("block ") else {
        return ("blocks".to_string(), "blocks".to_string());
    };
    let split = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (index, tail) = rest.split_at(split);
    let tail = tail.trim_start();

    // A field the sentence names in backticks right after the block: "block 0 `url` is missing".
    if let Some(quoted) = tail.strip_prefix('`') {
        if let Some(end) = quoted.find('`') {
            let field = &quoted[..end];
            if !field.is_empty() {
                return (format!("{index}.{field}"), field.to_string());
            }
        }
    }

    let mut steps: Vec<&str> = Vec::new();
    for token in tail.split_whitespace() {
        let pathlike = token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']'));
        let structural = token.contains('.') || token.contains('[');
        if !pathlike || (!structural && SENTENCE_WORDS.contains(&token)) || token.is_empty() {
            break;
        }
        steps.push(token);
        // One token past a bracket or a dot is the end of the path in every rule the document
        // states; the word after it is the rule itself ("children[1] title is …").
        if structural && token.contains(']') && !token.ends_with(']') {
            break;
        }
    }
    if steps.is_empty() {
        return (index.to_string(), String::new());
    }
    let path = format!("{index}.{}", steps.join("."));
    let field = steps
        .last()
        .map(|step| {
            step.rsplit_once('.')
                .map(|(_, field)| field)
                .unwrap_or(step)
                .split('[')
                .next()
                .unwrap_or(step)
                .to_string()
        })
        .unwrap_or_default();
    (path, field)
}

// ---- the catalogue -----------------------------------------------------------------

/// One entry of the catalogue: what a kind is for, when to reach for it, the fields it takes in
/// words, the ones it cannot be without, and a block that validates.
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub kind: String,
    /// The `for` of the JSON: what the block is. (A Rust keyword, hence the rename.)
    #[serde(rename = "for")]
    pub for_: String,
    pub use_when: String,
    pub fields: String,
    /// Fields the block is meaningless without. The validator refuses a block missing one, by name.
    #[serde(default)]
    pub requires: Vec<String>,
    /// A block of this kind, exactly as the host expects it. Every example in the file validates;
    /// a test proves it, because a catalogue that teaches blocks the host rejects is worse than none.
    pub example: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Catalogue {
    pub about: String,
    pub icons: Vec<String>,
    pub blocks: Vec<Entry>,
}

static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
static CATALOGUE_VALUE: OnceLock<Value> = OnceLock::new();

/// The parsed catalogue. Embedded, so this cannot fail on a deployed host; the test below fails
/// first if the file is not valid JSON or an example does not validate.
pub fn catalogue() -> &'static Catalogue {
    CATALOGUE.get_or_init(|| {
        serde_json::from_str(CATALOGUE_JSON).expect("assets/blocks/catalog.json is well formed")
    })
}

/// The catalogue as JSON, for the route. Parsed once and cloned per request (it is a few dozen KB).
pub fn catalogue_value() -> &'static Value {
    CATALOGUE_VALUE.get_or_init(|| {
        serde_json::from_str(CATALOGUE_JSON).expect("assets/blocks/catalog.json is well formed")
    })
}

/// The entry for a block kind, or `None` for a type this host does not draw.
pub fn entry(kind: &str) -> Option<&'static Entry> {
    catalogue().blocks.iter().find(|entry| entry.kind == kind)
}

/// Every kind the catalogue lists, in the catalogue's order.
pub fn kinds() -> Vec<&'static str> {
    catalogue()
        .blocks
        .iter()
        .map(|entry| entry.kind.as_str())
        .collect()
}

// ---- validation --------------------------------------------------------------------

/// A whole card body, checked: the document shape first, then every block in order, stopping at the
/// first refusal. This is the one entry point both doors use.
///
/// ```text
/// validate_card(&json!({"blocks": [{"type": "text", "text": "hi"}]}))  -> Ok(())
/// validate_card(&json!({"blocks": [{"type": "chart"}]}))
///   -> Err(Problem { path: "0", kind: "chart", field: "series",
///                    message: "block 0 is `chart` with no `series`" })
/// ```
pub fn validate_card(card: &Value) -> Result<(), Problem> {
    let blocks = document_blocks(card)?;
    for (index, block) in blocks.iter().enumerate() {
        crate::cards::check_block(block, &format!("block {index} "), 0, true)?;
    }
    Ok(())
}

/// Every problem in a block list: the first broken thing in each block, so a bot fixing a ten-block
/// card is told about all ten rather than one per round trip. The document checks short-circuit (a
/// body that is not a list of 1-60 objects has no blocks to walk).
pub fn validate_blocks(blocks: &[Value]) -> Vec<Problem> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            crate::cards::check_block(block, &format!("block {index} "), 0, true).err()
        })
        .collect()
}

fn document_blocks(card: &Value) -> Result<&[Value], Problem> {
    let limit = crate::cards::MAX_BLOCKS;
    match card.get("blocks") {
        Some(Value::Array(items)) => {
            if items.is_empty() || items.len() > limit {
                return Err(Problem::document(format!(
                    "holds {} entries; a card holds 1-{limit} blocks",
                    items.len()
                )));
            }
            Ok(items)
        }
        Some(other) => Err(Problem::document(format!(
            "must be a list of 1-{limit} block objects, not {}",
            crate::cards::shape(other)
        ))),
        None => Err(Problem::document(format!(
            "must be a list of 1-{limit} block objects"
        ))),
    }
}

// ---- routes ------------------------------------------------------------------------

/// `GET /v1/blocks/catalog` — the catalogue: `about`, `icons` and one entry per kind.
pub async fn catalog_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(catalogue_value().clone()))
}

/// `POST /v1/blocks/validate` — pre-flight for an app or a bot: the same validator, answering
/// `{ok, problems}` instead of refusing the write.
///
/// The body is `{"blocks": [...]}`; a whole card body (`{"kind": "blocks", "blocks": [...]}`) is
/// accepted too, because that is exactly the document a bot already has in hand.
pub async fn validate_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    // A bare array is the block list itself: the shortest form a caller can send.
    let card = match &body {
        Value::Array(_) => json!({ "blocks": body }),
        Value::Object(_) => body.clone(),
        other => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "detail": format!(
                        "the body must be an object with `blocks` or a list of blocks, not {}",
                        crate::cards::shape(other)
                    ),
                })),
            ))
        }
    };
    let problems: Vec<Value> = match document_blocks(&card) {
        Err(problem) => vec![problem.to_json()],
        Ok(blocks) => validate_blocks(blocks)
            .iter()
            .map(Problem::to_json)
            .collect(),
    };
    Ok(Json(json!({
        "ok": problems.is_empty(),
        "problems": problems,
    })))
}

/// `GET /v1/blocks/recipes` — the layouts that ship, each with the one line saying what it is for.
pub async fn recipes_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let listed: Vec<Value> = recipes()
        .iter()
        .map(|recipe| json!({"name": recipe.name, "for": recipe.for_}))
        .collect();
    Ok(Json(json!({ "recipes": listed })))
}

/// `GET /v1/blocks/recipes/{name}` — one recipe: `{name, for, blocks}`.
pub async fn recipe_route(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    UrlPath(name): UrlPath<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let Some(recipe) = recipes().iter().find(|recipe| recipe.name == name) else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({
                "detail": format!(
                    "there is no recipe called `{name}` (known: {})",
                    recipes().iter().map(|r| r.name.clone()).collect::<Vec<_>>().join(", ")
                ),
                "code": "not_found",
            })),
        ));
    };
    Ok(Json(json!({
        "name": &recipe.name,
        "for": &recipe.for_,
        "blocks": &recipe.blocks,
    })))
}

/// One shipped recipe, parsed.
#[derive(Debug, Clone, Deserialize)]
pub struct Recipe {
    pub name: String,
    #[serde(rename = "for")]
    pub for_: String,
    /// The full block list, ready to be copied into a card.
    pub blocks: Value,
}

static PARSED_RECIPES: OnceLock<Vec<Recipe>> = OnceLock::new();

fn recipes() -> &'static [Recipe] {
    PARSED_RECIPES.get_or_init(|| {
        RECIPES
            .iter()
            .map(|(name, text)| {
                let recipe: Recipe = serde_json::from_str(text)
                    .unwrap_or_else(|_| panic!("assets/blocks/recipes/{name}.json is well formed"));
                assert_eq!(recipe.name, *name, "recipe file {name}.json names another recipe");
                recipe
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    //! The catalogue and the recipes are guards over the *renderers*, not documentation: every
    //! example and every recipe must pass the same validator a bot's card passes, and the kind list
    //! must be exactly the one every other surface draws.

    use super::*;

    fn card(blocks: Value) -> Value {
        json!({"kind": "blocks", "blocks": blocks})
    }

    #[test]
    fn the_catalogue_parses_and_lists_every_kind_the_host_draws() {
        let kinds = kinds();
        assert_eq!(
            kinds,
            crate::cards::BLOCK_TYPES.to_vec(),
            "the catalogue and the host's table disagree: a kind is in one and not the other"
        );
        // 37 is the count `docs/BLOCKS.md` and `Tests/test_blocks_swift.py` both hold.
        assert_eq!(kinds.len(), 37);
        assert!(catalogue().about.contains("blocks"));
        assert_eq!(catalogue().icons.len(), 31);
    }

    #[test]
    fn every_catalogue_example_is_a_block_the_host_accepts() {
        for entry in &catalogue().blocks {
            let found = entry.example.get("type").and_then(Value::as_str);
            assert_eq!(
                found,
                Some(entry.kind.as_str()),
                "{}: the example is not a block of that kind",
                entry.kind
            );
            if let Err(message) =
                crate::cards::validate_blocks(&card(json!([entry.example.clone()])))
            {
                panic!("{} teaches a block the host rejects: {message}", entry.kind);
            }
        }
    }

    #[test]
    fn every_example_carries_the_fields_its_entry_says_it_cannot_lose() {
        for entry in &catalogue().blocks {
            for field in &entry.requires {
                assert!(
                    entry.example.get(field).is_some(),
                    "{}: the example has no `{field}`, which the entry says is required",
                    entry.kind
                );
            }
        }
    }

    #[test]
    fn every_entry_says_what_it_is_for_and_when_to_use_it() {
        for entry in &catalogue().blocks {
            for (name, text) in [
                ("for", &entry.for_),
                ("use_when", &entry.use_when),
                ("fields", &entry.fields),
            ] {
                assert!(
                    text.trim().len() >= 3,
                    "{}: `{name}` is too thin to teach a bot anything — {text:?}",
                    entry.kind
                );
            }
        }
    }

    #[test]
    fn every_recipe_is_a_card_the_host_accepts_and_uses_only_known_kinds() {
        for recipe in recipes() {
            if let Err(message) =
                crate::cards::validate_blocks(&card(recipe.blocks.clone()))
            {
                panic!("recipe `{}` is refused by the validator: {message}", recipe.name);
            }
            assert!(!recipe.for_.trim().is_empty(), "{}: no `for`", recipe.name);
            for block in recipe.blocks.as_array().expect("a block list") {
                let kind = block.get("type").and_then(Value::as_str).expect("a type");
                assert!(
                    entry(kind).is_some(),
                    "recipe `{}` uses `{kind}`, which the catalogue does not list",
                    recipe.name
                );
            }
        }
    }

    #[test]
    fn the_shipped_recipe_list_is_the_recipe_directory() {
        // `RECIPES` is what is embedded (and therefore served); the directory is what a person
        // edits. A file on disk that nobody added is a recipe no host serves.
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/blocks/recipes");
        let mut on_disk: Vec<String> = std::fs::read_dir(&directory)
            .expect("assets/blocks/recipes")
            .filter_map(|found| found.ok())
            .filter_map(|found| {
                let path = found.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    return None;
                }
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().to_string())
            })
            .collect();
        on_disk.sort();
        let mut embedded: Vec<String> = RECIPES.iter().map(|(name, _)| name.to_string()).collect();
        embedded.sort();
        assert_eq!(on_disk, embedded, "a recipe on disk is not embedded, or the other way round");
    }

    #[test]
    fn a_problem_addresses_the_field_it_is_about() {
        // `chart` cannot be without its `kind` (bar/line/…) and its `series`; with the kind given,
        // the refusal is about the series, and it says so.
        let problem =
            validate_card(&json!({"blocks": [{"type": "chart", "kind": "bar"}]})).unwrap_err();
        assert_eq!(problem.kind, "chart");
        assert_eq!(problem.field, "series");
        assert_eq!(problem.path, "0.series");
        assert_eq!(problem.message, "block 0 is `chart` with no `series`");

        let nested = validate_card(&json!({"blocks": [
            {"type": "section", "children": [{"type": "text"}]}
        ]}))
        .unwrap_err();
        assert_eq!(nested.kind, "text");
        assert_eq!(nested.field, "text");
        assert_eq!(nested.path, "0.children[0].text");

        let unknown = validate_card(&json!({"blocks": [{"type": "chartt"}]})).unwrap_err();
        assert_eq!(unknown.kind, "chartt");
        assert_eq!(unknown.field, "type");
        assert!(
            unknown.message.starts_with("block 0 has type `chartt`"),
            "{}",
            unknown.message
        );

        let wrong_type =
            validate_card(&json!({"blocks": [{"type": "bar", "label": "x", "value": "42"}]}))
                .unwrap_err();
        assert_eq!(wrong_type.kind, "bar");
        assert_eq!(wrong_type.field, "value");
        assert_eq!(
            wrong_type.message,
            "block 0 value is a string where a number belongs"
        );

        let empty = validate_card(&json!({"blocks": []})).unwrap_err();
        assert_eq!(empty.path, "blocks");
        assert_eq!(empty.message, "blocks holds 0 entries; a card holds 1-60 blocks");
    }

    #[test]
    fn the_save_path_and_the_route_answer_with_the_same_sentence() {
        // The whole point of one validator: what a bot is refused when it writes the card is what
        // the pre-flight route reports.
        let body = json!({"blocks": [
            {"type": "text", "text": "fine"},
            {"type": "kpis", "items": [{"label": "one", "value": 1}]}
        ]});
        let refused = crate::cards::validate_blocks(&body).unwrap_err();
        let problems = validate_blocks(body["blocks"].as_array().unwrap());
        assert_eq!(refused, problems[0].message);
    }
}
