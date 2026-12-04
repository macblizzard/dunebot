//! The sidebar's roster: which bots, in which group, under which heading — from the host's own
//! categories.
//!
//! **The categories are the host's, not this page's.** `duned/src/categories.rs` keeps them in one
//! `0600` `categories.json` per host, and every app reads that same file: the Mac assigns a bot to
//! `work` and the phone shows it there on its next read. So this module reads it **per request** —
//! [`read`] is called once per page render and never cached, which is what makes a bot moved in an
//! app show up moved here without a rebuild or a restart.
//!
//! Where the truth lives depends on the host, and the rule is the apps' (`Sources/DuneAppKit/BotCategoryRoutes.swift`):
//!
//! * a host **with no engine** serves the file, and this reads it;
//! * a host **with an engine** keeps its categories on the engine's socket (`bots.categories`), and
//!   `GET /v1/categories` answers `501 engine_only` there. The apps fall back to the engine, so this
//!   does too — with a short timeout, because a page render is not a place to wait sixty seconds on
//!   a socket. If the engine does not answer, the file is read and the page still renders.
//!
//! The grouping itself is [`group`], one pure function over (bots, document): the categories in the
//! owner's arrangement — including an empty one, so it can be seen and filled — and **Uncategorized**
//! last, always, exactly the order `BotGrouping.groups` produces on the Mac. `Tests/test_web_shell.py`
//! pins that this is the only grouping in the web app, and the Rust tests in `web::tests` pin its
//! order, its counts and the fallback below.

use super::BotRow;
use crate::categories::{Category, Categories};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

/// The heading the apps draw for a bot nobody has filed. Spelled the same as
/// `BotGrouping.uncategorizedName`.
pub const UNCATEGORISED: &str = "Uncategorized";

/// The one heading when this host has no categories at all — with [`NO_CATEGORIES`] said in the
/// markup, because one group over every bot is "unfiled", not "one group".
pub const ALL_BOTS: &str = "All bots";

/// The sentence the page prints under [`ALL_BOTS`]. One string, one place: the fallback has to admit
/// itself rather than look like a design choice.
pub const NO_CATEGORIES: &str =
    "This host has no categories yet, so every bot is listed in one group. \
     Group them in the app and this list follows.";

/// How long a page waits for the engine to answer about categories. A sidebar heading is worth a
/// round trip, not a stall: past this the file is read and the page renders.
const ENGINE_PATIENCE: Duration = Duration::from_millis(1_500);

/// Where the headings came from, so the page can say so where it matters.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// This host's own `categories.json`.
    Host,
    /// The engine's socket, on a host the engine owns.
    Engine,
    /// Neither has any categories yet.
    None,
}

/// One heading: a category the owner made, or one of the three the app draws itself.
pub struct Group {
    /// The category's name, or `""` for a group this app invented.
    pub name: String,
    pub bots: Vec<BotRow>,
    /// Uncategorized, and the no-categories fallback: drawn last, and never renamable.
    pub uncategorised: bool,
    /// The Mac's **Pinned** heading: the device-local pins, above the owner's categories.
    pub pinned: bool,
}

/// The heading the apps draw for the pinned bots, spelled as `BotGrouping.pinnedName`.
pub const PINNED: &str = "Pinned";

/// A page render's whole sidebar: the groups in drawing order, and where they came from.
pub struct Roster {
    pub groups: Vec<Group>,
    pub source: Source,
}

impl Roster {
    /// The first bot this roster draws: the first row of the first group that has one, groups in
    /// drawing order. `/app` lands here, so the landing page and the sidebar cannot disagree about
    /// which bot is first — this is a read of the drawing, not a second sort.
    pub fn first(&self) -> Option<&BotRow> {
        self.groups.iter().flat_map(|group| group.bots.iter()).next()
    }

    /// True when this host has no categories, and the page must say so rather than imply one group.
    pub fn fallback(&self) -> bool {
        self.source == Source::None
    }
}

/// Read this host's categories right now. Never cached — see the module note.
pub async fn read(web: &super::Web) -> Roster {
    if crate::categories::engine_owns(&web.app.engine_home) {
        let call = crate::engine_client::rpc(
            &web.app.engine_ws,
            web.app.engine_token(),
            "bots.categories",
            serde_json::json!({}),
        );
        if let Ok(Ok(answer)) = tokio::time::timeout(ENGINE_PATIENCE, call).await {
            let document = engine_document(&answer);
            let source = if document.categories.is_empty() { Source::None } else { Source::Engine };
            return Roster {
                groups: group(super::bots(web), &document, &super::pins::current()),
                source,
            };
        }
        eprintln!("web: the engine did not answer bots.categories; using this host's own file");
    }
    match crate::categories::read(&web.home) {
        Ok(document) => {
            let source = if document.categories.is_empty() { Source::None } else { Source::Host };
            Roster { groups: group(super::bots(web), &document, &super::pins::current()), source }
        }
        // A hand-edited or half-written file must not take the sidebar down with it: the roster
        // still draws, every bot unhidden, and the fallback sentence says why.
        Err(error) => {
            eprintln!("web: could not read this host's categories: {error}");
            Roster {
                groups: group(super::bots(web), &Categories::default(), &super::pins::current()),
                source: Source::None,
            }
        }
    }
}

/// Fold the bots into the owner's categories — the whole grouping, in one function.
///
/// * the **Pinned** group first, when this browser has pinned anything — the Mac's
///   `BotGrouping.pinnedName` heading, drawn above every category, and those bots are not repeated
///   under their own group;
/// * the categories in the owner's arrangement (`Categories::arranged`), **including** one with no
///   bots, because a heading that appears only once it has a member is a heading nobody can fill;
/// * a bot whose `category` names no group is unfiled rather than invisible;
/// * **Uncategorized** last, always, as the apps draw it;
/// * inside every group the order is [`order_rows`] — pinned first, then newest, then name.
///
/// A host with no categories at all is one heading over everything ([`ALL_BOTS`]), which the page
/// marks as the fallback.
pub fn group(mut rows: Vec<BotRow>, document: &Categories, pinned: &super::pins::Pinned) -> Vec<Group> {
    let arranged = document.arranged();
    let mut groups: Vec<Group> = Vec::new();

    // The Mac's Pinned section: the device-local list, above everything. It is not a category and is
    // never editable, which is why it is drawn from the pins rather than from `categories.json`.
    let (mut pinned_rows, mut rest): (Vec<BotRow>, Vec<BotRow>) =
        rows.drain(..).partition(|row| pinned.contains(&row.id));
    order_rows(&mut pinned_rows, pinned);
    if !pinned_rows.is_empty() {
        groups.push(Group {
            name: PINNED.to_string(),
            bots: pinned_rows,
            uncategorised: false,
            pinned: true,
        });
    }

    if arranged.is_empty() {
        order_rows(&mut rest, pinned);
        if !rest.is_empty() || groups.is_empty() {
            groups.push(Group {
                name: ALL_BOTS.to_string(),
                bots: rest,
                uncategorised: true,
                pinned: false,
            });
        }
        return groups;
    }

    let mut buckets: Vec<Vec<BotRow>> = arranged.iter().map(|_| Vec::new()).collect();
    let mut unfiled: Vec<BotRow> = Vec::new();
    for mut row in rest.drain(..) {
        // The document's own name is written back onto the row, so the markup can carry
        // `data-category` without a second lookup.
        match document.category_of(&row.id).and_then(|name| {
            arranged.iter().position(|category| category.name.eq_ignore_ascii_case(name))
        }) {
            Some(index) => {
                row.category = Some(arranged[index].name.clone());
                buckets[index].push(row);
            }
            None => {
                row.category = None;
                unfiled.push(row);
            }
        }
    }

    groups.extend(
        arranged
            .iter()
            .zip(buckets.into_iter())
            .map(|(category, mut bots)| {
                order_rows(&mut bots, pinned);
                Group {
                    name: category.name.clone(),
                    bots,
                    uncategorised: false,
                    pinned: false,
                }
            }),
    );
    order_rows(&mut unfiled, pinned);
    groups.push(Group {
        name: UNCATEGORISED.to_string(),
        bots: unfiled,
        uncategorised: true,
        pinned: false,
    });
    groups
}

/// The web app's **one** ordering function: pinned first, then newest last message, then name.
///
/// It is the same answer `BotOrdering.order` gives the Mac, and it is deliberately the only place in
/// this crate that sorts roster rows — `Tests/test_web_nav.py` pins both facts, so a second ordering
/// cannot appear beside it and disagree about where a pinned bot goes.
pub fn order_rows(rows: &mut [BotRow], pinned: &super::pins::Pinned) {
    rows.sort_by(|left, right| {
        let left_pinned = if pinned.contains(&left.id) { 0 } else { 1 };
        let right_pinned = if pinned.contains(&right.id) { 0 } else { 1 };
        left_pinned
            .cmp(&right_pinned)
            .then_with(|| {
                let left_at = left.at.unwrap_or(0.0);
                let right_at = right.at.unwrap_or(0.0);
                right_at
                    .partial_cmp(&left_at)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| left.id.cmp(&right.id))
    });
}

/// The engine's `bots.categories` answer, as this module's document.
///
/// The engine speaks the pre-file contract — `{categories:[{id,name}], assignments:{bot:id},
/// order:[id]}` — because that is the shape the apps fall back to. The names are the keys here, as
/// in `categories.rs`: a group is identified by what it is called, so the two answers cannot disagree
/// about which group a bot is in.
pub fn engine_document(answer: &Value) -> Categories {
    let mut document = Categories::default();
    let mut by_id: HashMap<String, String> = HashMap::new();
    for (index, item) in answer
        .get("categories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| item.get("name").and_then(Value::as_str))
            .unwrap_or_default()
            .to_string();
        if id.is_empty() {
            continue;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string();
        let order = item.get("order").and_then(Value::as_i64).unwrap_or(index as i64);
        by_id.insert(id, name.clone());
        document.categories.push(Category { name, order });
    }

    // The arrangement is a list of ids (`order`), and it is what the apps read: a move rewrites the
    // list rather than one slot, so it wins over a stale per-category `order` field.
    if let Some(order) = answer.get("order").and_then(Value::as_array) {
        for (index, id) in order.iter().filter_map(Value::as_str).enumerate() {
            if let Some(category) = document
                .categories
                .iter_mut()
                .find(|category| by_id.get(id).is_some_and(|name| *name == category.name))
            {
                category.order = index as i64;
            }
        }
    }

    if let Some(assignments) = answer.get("assignments").and_then(Value::as_object) {
        for (bot, id) in assignments {
            if let Some(name) = id.as_str().and_then(|id| by_id.get(id)) {
                document.bots.insert(bot.clone(), name.clone());
            }
        }
    }
    document
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, at: Option<f64>) -> BotRow {
        BotRow {
            id: id.to_string(),
            harness: "opencode".to_string(),
            model: None,
            live: false,
            answering: false,
            bound: true,
            problem: None,
            category: None,
            preview: None,
            at,
        }
    }

    fn none() -> super::super::pins::Pinned {
        super::super::pins::Pinned::default()
    }

    fn document(categories: &[(&str, i64)], bots: &[(&str, &str)]) -> Categories {
        Categories {
            categories: categories
                .iter()
                .map(|(name, order)| Category { name: name.to_string(), order: *order })
                .collect(),
            bots: bots
                .iter()
                .map(|(bot, name)| (bot.to_string(), name.to_string()))
                .collect(),
        }
    }

    #[test]
    fn the_hosts_order_wins_and_uncategorised_is_last() {
        let doc = document(&[("lab", 1), ("work", 0)], &[("cody", "lab"), ("aria", "work")]);
        let groups = group(vec![row("aria", Some(2.0)), row("cody", Some(1.0)), row("sol", None)], &doc, &none());
        let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
        assert_eq!(names, ["work", "lab", UNCATEGORISED]);
        assert_eq!(groups[0].bots.len(), 1);
        assert_eq!(groups[2].bots.len(), 1, "a bot with no group is drawn, not hidden");
        assert_eq!(groups[2].bots[0].id, "sol");
        assert!(groups[2].uncategorised);
        assert_eq!(groups[1].bots[0].category.as_deref(), Some("lab"));
    }

    #[test]
    fn an_empty_category_is_still_a_heading() {
        let doc = document(&[("work", 0), ("empty", 1)], &[]);
        let groups = group(vec![row("aria", None)], &doc, &none());
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[1].name, "empty");
        assert!(groups[1].bots.is_empty());
    }

    #[test]
    fn a_group_inside_is_newest_first() {
        let doc = document(&[("work", 0)], &[("a", "work"), ("b", "work")]);
        let groups = group(vec![row("a", Some(1.0)), row("b", Some(9.0))], &doc, &none());
        assert_eq!(groups[0].bots.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    }

    #[test]
    fn the_pinned_bots_are_a_heading_above_the_categories_and_not_repeated_in_them() {
        let doc = document(&[("work", 0)], &[("a", "work"), ("b", "work")]);
        let pins = super::super::pins::Pinned::from_ids(["b".to_string(), "z".to_string()]);
        let groups = group(
            vec![row("a", Some(9.0)), row("b", Some(1.0)), row("z", None)],
            &doc,
            &pins,
        );
        let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
        assert_eq!(names, [PINNED, "work", UNCATEGORISED]);
        assert!(groups[0].pinned);
        assert_eq!(
            groups[0].bots.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["b", "z"],
            "pinned first, then newest, then name"
        );
        assert_eq!(
            groups[1].bots.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["a"],
            "a pinned bot is not drawn twice"
        );
    }

    #[test]
    fn a_bot_filed_under_a_group_that_no_longer_exists_is_unfiled_not_invisible() {
        let doc = document(&[("work", 0)], &[("aria", "deleted-group")]);
        let groups = group(vec![row("aria", None)], &doc, &none());
        assert_eq!(groups.last().unwrap().name, UNCATEGORISED);
        assert_eq!(groups.last().unwrap().bots.len(), 1);
    }

    #[test]
    fn a_host_with_no_categories_is_one_group_and_says_so() {
        let groups = group(vec![row("aria", None)], &Categories::default(), &none());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, ALL_BOTS);
        assert!(groups[0].uncategorised);
        let roster = Roster { groups, source: Source::None };
        assert!(roster.fallback());
        assert!(NO_CATEGORIES.contains("no categories yet"));
    }

    #[test]
    fn the_first_row_is_the_first_bot_the_page_draws() {
        // `work` is the owner's first category but has no bots, so the page's first drawn row is
        // `lab`'s leader — the newest there — and never a second sort of the whole host.
        let doc = document(&[("work", 0), ("lab", 1)], &[("zoe", "lab"), ("aria", "lab")]);
        let groups = group(vec![row("aria", Some(1.0)), row("zoe", Some(9.0))], &doc, &none());
        let roster = Roster { groups, source: Source::Host };
        assert_eq!(roster.first().map(|row| row.id.as_str()), Some("zoe"));

        let empty = Roster {
            groups: group(Vec::new(), &Categories::default(), &none()),
            source: Source::None,
        };
        assert!(empty.first().is_none(), "a host with no bots has no first row");
    }

    #[test]
    fn the_engines_old_contract_reads_as_the_same_document() {
        let answer = serde_json::json!({
            "categories": [{"id": "c1", "name": "work"}, {"id": "c2", "name": "lab"}],
            "assignments": {"aria": "c1", "cody": "c2"},
            "order": ["c2", "c1"]
        });
        let doc = engine_document(&answer);
        let names: Vec<&str> = doc.arranged().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["lab", "work"], "the arrangement list is the order");
        assert_eq!(doc.category_of("aria"), Some("work"));
        assert_eq!(doc.category_of("cody"), Some("lab"));
    }
}
