//! A bot's face, drawn on the web.
//!
//! The Mac and the phone give a bot the same colour from the same identity hash
//! (`Sources/DuneUI/BotAvatarIdentity.swift`): a stored palette id or hex wins, anything else falls
//! through to FNV-1a over the id's UTF-16 units, fed to the reference's `shippedRandom` and indexed
//! into the eleven-entry palette. This module is that rule, ported, so a bot is the same colour in a
//! browser as it is on a desk — the whole point of a face is that you recognise it.
//!
//! The drawing is the brand's own dune, not a photograph and not an initial: a rounded tile in the
//! bot's colour with the mark's silhouette and its ember eyes. `docs/BRAND.md` forbids inverting the
//! eyes and forbids a seventh colour, so the tile carries the bot's colour at 18 % as its field and
//! the same colour solid as its body; the eyes stay ember over every one of them.
//!
//! Nothing here is client-side: the tile is inline SVG in the server's markup, which the CSP's
//! `img-src 'self' https:` and `style-src 'self'` both allow (an SVG element is not a style, and
//! there is no `style=` attribute anywhere in it).

use crate::store::Store;
use maud::{html, Markup, PreEscaped};
use std::collections::HashMap;
use serde_json::Value;

/// `BOT_COLOR_LIST`, in the reference's order — the order is load bearing, because the identity
/// hash picks an index into it. `(id, name, hex, the deeper value older bots were saved with)`.
///
/// `Tests/test_web_shell.py` reads this table and `Sources/DuneUI/BotAvatarPalette.swift` and fails
/// if the two lists differ by one entry or by one position.
pub const PALETTE: [(&str, &str, &str, Option<&str>); 11] = [
    ("white", "Staff White", "#FFFFFF", None),
    ("violet", "Executive Violet", "#A97EFE", Some("#8B5CF6")),
    ("green", "Emerald", "#00C972", Some("#10B981")),
    ("orange", "Forge Orange", "#FF781C", Some("#F97316")),
    ("cyan", "Cyber Cyan", "#1CC3B0", Some("#06B6D4")),
    ("blue", "Cobalt Blue", "#2A92FE", Some("#3B82F6")),
    ("yellow", "Amber Gold", "#FFAF38", Some("#EAB308")),
    ("brown", "Caramel Bronze", "#A27952", Some("#8D6E63")),
    ("red", "Crimson Red", "#FF3E51", Some("#EF4444")),
    ("magenta", "Neon Pink", "#FF5EB1", Some("#EC4899")),
    ("gray", "Slate Silver", "#94A3B8", Some("#64748B")),
];

/// The mark's silhouette, in the brand's 1024 grid (the same path `docs/brand/master-32.svg` and the
/// rail's mark use). One constant so a tile cannot be drawn from a second, slightly different dune.
const DUNE: &str = "M 150 812 C 250 706 330 566 512 474 C 624 418 706 470 764 546 C 816 614 852 722 884 812 Z";

/// Every bot's colour, read from the host's `bot-icons` document in **one** read — the field the
/// apps write through `PUT /v1/bot-icons/{bot}`. A page draws a dozen faces, and a dozen reads of
/// the same document is a dozen round trips to SQLite for one answer.
pub fn table(store: &Store) -> HashMap<String, String> {
    let doc = store.doc_or(crate::bridge_routes::DOC_ICONS, Value::Null);
    let mut colours = HashMap::new();
    for (bot, entry) in doc.get("faces").and_then(Value::as_object).into_iter().flatten() {
        if let Some(raw) = entry.get("avatar").and_then(Value::as_str) {
            colours.insert(bot.clone(), colour(bot, Some(raw)));
        }
    }
    colours
}

/// The colour for one bot from a [`table`] — a bot with no entry keeps its identity hash.
pub fn for_bot(table: &HashMap<String, String>, bot: &str) -> String {
    table.get(bot).cloned().unwrap_or_else(|| colour(bot, None))
}

/// The colour a bot wears: `#RRGGBB`, uppercase.
///
/// The four stored shapes are the ones `parseBotAvatarValue` answers — a photo, a `#hex::shape_N`, a
/// plain `#hex`, and anything else (a palette id or display name). A value that is none of those is
/// not a refusal: it falls through to the identity hash, exactly as the apps do.
pub fn colour(bot: &str, stored: Option<&str>) -> String {
    if let Some(raw) = stored.map(str::trim).filter(|raw| !raw.is_empty()) {
        if !raw.starts_with("data:image/") {
            // `#A97EFE::shape_1` — the colour is the head, the shape is not this module's business.
            let head = raw.split("::shape_").next().unwrap_or(raw).trim();
            if let Some(colour) = palette_match(head) {
                return colour;
            }
            if is_hex(head) {
                return head.to_uppercase();
            }
        }
    }
    hashed_colour(bot)
}

/// A palette entry by id, by display name, by current hex or by the deeper hex it used to carry.
fn palette_match(value: &str) -> Option<String> {
    PALETTE
        .iter()
        .find(|(id, name, hex, previous)| {
            value.eq_ignore_ascii_case(id)
                || value.eq_ignore_ascii_case(name)
                || value.eq_ignore_ascii_case(hex)
                || previous.is_some_and(|deep| value.eq_ignore_ascii_case(deep))
        })
        .map(|(_, _, hex, _)| hex.to_string())
}

/// `#abc` and `#aabbcc`.
pub fn is_hex(value: &str) -> bool {
    let digits = match value.strip_prefix('#') {
        Some(digits) => digits,
        None => return false,
    };
    (digits.len() == 3 || digits.len() == 6) && digits.chars().all(|c| c.is_ascii_hexdigit())
}

/// `resolvePersonaColorDef`'s fallback: the identity hash, one `shippedRandom` draw, indexed into the
/// palette. Both XORs are against the same constant, as in the reference.
fn hashed_colour(bot: &str) -> String {
    const CONSTANT: u32 = 2_654_435_769;
    let seed = shipped_hash(bot) ^ CONSTANT;
    let mut random = Random::new(seed ^ CONSTANT);
    let index = (random.next() * PALETTE.len() as f64).floor() as usize;
    PALETTE[index % PALETTE.len()].2.to_string()
}

/// FNV-1a over UTF-16 code units — not bytes. An id with an emoji is a surrogate pair on the wire and
/// two units here, and the reference hashes the units.
fn shipped_hash(value: &str) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for unit in value.encode_utf16() {
        hash = (hash ^ u32::from(unit)).wrapping_mul(16_777_619);
    }
    hash
}

/// The reference's `shippedRandom`: mulberry32, in 32-bit wrapping arithmetic.
struct Random {
    value: i32,
}

impl Random {
    fn new(seed: u32) -> Self {
        Self { value: seed as i32 }
    }

    fn next(&mut self) -> f64 {
        self.value = self.value.wrapping_add(1_831_565_813);
        let mut next = imul(self.value ^ shr(self.value, 15), 1 | self.value);
        next = (next.wrapping_add(imul(next ^ shr(next, 7), 61 | next))) ^ next;
        f64::from((next ^ shr(next, 14)) as u32) / 4_294_967_296.0
    }
}

/// `Math.imul`: the low 32 bits of the product, as a signed value.
fn imul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

/// `value >>> bits`: a logical shift, so the sign bit is not dragged in.
fn shr(value: i32, bits: i32) -> i32 {
    ((value as u32) >> bits) as i32
}

/// A bot's face as a tile: `class` is the page's own hook (a roster row's face, the header pill's).
pub fn markup(bot: &str, colour: &str, class: &str) -> Markup {
    // The colour comes from `colour()`, which only ever answers a palette hex or a stored hex — it
    // is interpolated into a presentation attribute, never into a style or a script.
    let tile = format!(
        concat!(
            r##"<svg viewBox="0 0 1024 1024" role="presentation" focusable="false" "##,
            r##"width="100%" height="100%">"##,
            r##"<rect width="1024" height="1024" rx="232" fill="{colour}" fill-opacity="0.18"/>"##,
            r##"<path d="{dune}" fill="{colour}"/>"##,
            r##"<ellipse cx="452" cy="586" rx="33" ry="38" fill="#E07A3F"/>"##,
            r##"<ellipse cx="572" cy="586" rx="33" ry="38" fill="#E07A3F"/></svg>"##,
        ),
        colour = colour,
        dune = DUNE,
    );
    html! {
        span class=(class) title=(bot) aria-hidden="true" {
            (PreEscaped(tile))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_palette_id_beats_the_hash() {
        assert_eq!(colour("cody", Some("violet")), "#A97EFE");
        assert_eq!(colour("cody", Some("Executive Violet")), "#A97EFE");
        assert_eq!(colour("cody", Some("#a97efe")), "#A97EFE");
        assert_eq!(colour("cody", Some("#8B5CF6")), "#A97EFE", "the value old bots were saved with");
        assert_eq!(colour("cody", Some("#A97EFE::shape_3")), "#A97EFE");
        assert_eq!(colour("cody", Some("#123456")), "#123456", "a custom hex is kept");
        assert_eq!(colour("cody", Some("data:image/png;base64,AAA")), hashed_colour("cody"),
                   "a photo carries no colour of its own");
        assert_eq!(colour("cody", Some("nonsense")), hashed_colour("cody"));
    }

    /// The hash is a port, so it is pinned to a value this repository computes: changing the maths
    /// changes every bot's colour on both clients, which is the bug this test exists to catch.
    ///
    /// `Tests/test_web_shell.py` recomputes these two rows independently, in Python, from the same
    /// reference algorithm — so a transcription error on one side fails without needing a Mac.
    #[test]
    fn the_identity_hash_is_the_reference_one() {
        assert_eq!(hashed_colour("cody"), "#94A3B8");
        assert_eq!(hashed_colour("aria"), "#FF3E51");
        // An id with an emoji hashes its two UTF-16 units, not its four UTF-8 bytes.
        assert_eq!(hashed_colour("dune🌵"), "#00C972");
    }

    #[test]
    fn a_face_is_svg_with_the_bots_own_colour_and_ember_eyes() {
        let body = markup("aria", "#A97EFE", "face").into_string();
        assert!(body.starts_with("<span class=\"face\" title=\"aria\" aria-hidden=\"true\">"));
        assert!(body.contains("fill=\"#A97EFE\""), "{body}");
        assert!(body.contains(DUNE), "the tile carries the brand's dune");
        assert_eq!(body.matches("#E07A3F").count(), 2, "two eyes, ember, never inverted");
        assert!(!body.contains("style="), "the page's CSP is `style-src 'self'`");
    }
}
