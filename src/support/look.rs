//! The theme that somebody chose, as resources/js/hooks/useTheme.ts keeps it in the browser. The page paints with
//! it before anything else runs, so it can hold known names and plain colours and nothing else.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use laravel::db;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::models::User;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    mode: Mode,
    dark: Pick,
    light: Pick,
    /// From before there was a list of own themes. The browser moves it there and does not send it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    own: Option<Theme>,
    accent: Option<Hex>,
    /// The corners and the menu are for the ready themes. An own one has its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    menu: Option<Menu>,
    /// The colours that the browser worked out from the choice. The first page on a new device needs them.
    paint: Paints,
}

impl Look {
    /// The own themes that show with this choice, by day and in the dark.
    fn own_keys(&self) -> impl Iterator<Item = &Key> {
        [&self.dark, &self.light]
            .into_iter()
            .filter(|pick| pick.id == Picked::Own)
            .filter_map(|pick| pick.theme.as_ref().map(|theme| &theme.key))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Dark,
    Light,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Base {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Cards {
    Flat,
    Outlined,
    Raised,
}

/// Normal is not written, so a record from before there were corners is still whole.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Corners {
    Sharp,
    Round,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Ready {
    Raised,
    Dark,
    Harbour,
    Light,
    Paper,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Picked {
    Raised,
    Dark,
    Harbour,
    Light,
    Paper,
    Own,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pick {
    id: Picked,
    cards: Option<Cards>,
    /// What the own theme took the place of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instead: Option<ReadyPick>,
    /// The own theme itself, so that no page needs the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theme: Option<OwnTheme>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadyPick {
    id: Ready,
    cards: Option<Cards>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Theme {
    name: Name,
    base: Base,
    page: Hex,
    card: Hex,
    accent: Hex,
    cards: Cards,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    menu: Option<Menu>,
}

/// One of the list, with the key that it has there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnTheme {
    key: Key,
    name: Name,
    base: Base,
    page: Hex,
    card: Hex,
    accent: Hex,
    cards: Cards,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    menu: Option<Menu>,
}

/// What a browser did with one theme of the list. No theme: it is removed.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    key: Key,
    theme: Option<Theme>,
    /// Only when the list has none with this key: for one that comes from an older record, which may be behind.
    #[serde(default)]
    add: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Paints {
    dark: Option<Paint>,
    light: Option<Paint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Paint {
    cards: Cards,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tone: Option<Tone>,
    set: BTreeMap<Token, Colour>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Tone {
    Dark,
}

/// A text that passes this check.
macro_rules! checked {
    ($name:ident, $check:path, $what:literal) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl TryFrom<String> for $name {
            type Error = &'static str;

            fn try_from(text: String) -> Result<Self, Self::Error> {
                if $check(&text) { Ok(Self(text)) } else { Err($what) }
            }
        }
    };
}

checked!(Hex, is_hex, "not a colour");
checked!(Menu, is_menu, "not a colour for the menu");
checked!(Colour, is_colour, "not a colour");
checked!(Name, is_name, "not a name");
checked!(Token, is_token, "not a part of a theme");
checked!(Key, is_key, "not a key");

fn is_key(text: &str) -> bool {
    (1..=36).contains(&text.len())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

/// `#1a2b3c`
fn is_hex(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// A shade of the accent, or a colour of one's own. Quiet is not written, as with the corners.
fn is_menu(text: &str) -> bool {
    text == "accent" || is_hex(text)
}

/// `#1a2b3c`, or `rgb(26 43 60 / 0.12)` for a colour that lets something through.
fn is_colour(text: &str) -> bool {
    let number = |part: &str| part.len() <= 3 && part.bytes().all(|byte| byte.is_ascii_digit());
    let clear = || {
        let (rgb, alpha) = text.strip_prefix("rgb(")?.strip_suffix(')')?.split_once(" / 0.")?;
        let parts: Vec<_> = rgb.split(' ').collect();
        let good = parts.len() == 3
            && parts
                .into_iter()
                .chain([alpha])
                .all(|part| !part.is_empty() && number(part));
        Some(good)
    };
    is_hex(text) || clear().unwrap_or(false)
}

/// NAME in resources/js/lib/theme.ts, letter by letter: a name that only one of them takes would lose the theme.
fn is_name(text: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[\p{L}\p{N}][\p{L}\p{M}\p{N} ._'’&()+-]{0,39}$").expect("the pattern is written here")
    });
    NAME.is_match(text)
}

fn is_token(text: &str) -> bool {
    text.strip_prefix("--s-").is_some_and(|name| TOKENS.contains(&name))
}

/// The variables of app.css that a theme can set. theme.test.ts keeps this list equal to what the browser sends.
const TOKENS: [&str; 38] = [
    "accent",
    "accent-active",
    "accent-fg",
    "accent-hover",
    "accent-line",
    "accent-muted",
    "brand-mark",
    "canvas",
    "card-bottom",
    "card-light",
    "card-line",
    "card-top",
    "cell-neutral",
    "cell-none",
    "cell-quiet",
    "code-muted",
    "control",
    "control-hover",
    "control-line",
    "fg",
    "fg-2",
    "fg-muted",
    "fg-subtle",
    "head",
    "hover",
    "inset",
    "line",
    "line-muted",
    "line-strong",
    "menu",
    "on-accent",
    "overlay",
    "panel",
    "raised",
    "ring",
    "selected",
    "subtle",
    "sunken",
];

/// What the account has, for the browser that asks.
#[derive(Clone, Debug, Serialize)]
pub struct AccountLook {
    pub user: u64,
    /// Zero as long as nothing was saved.
    pub at: i64,
    /// With a time and no look, the account started over ([`forget`]).
    pub look: Option<Look>,
}

impl AccountLook {
    /// `None` when the row is from a version that this one cannot read: the browser then keeps what it has.
    pub async fn of(user: &User) -> laravel::Result<Option<Self>> {
        Self::unless(user.id, None).await
    }

    /// As [`Self::of`], and also `None` when the browser already has this one: its header says "user.at".
    pub async fn unless(user: u64, known: Option<&str>) -> laravel::Result<Option<Self>> {
        let id = i64::try_from(user)?;
        let known = known
            .and_then(|text| text.split_once('.'))
            .filter(|(person, _)| *person == id.to_string())
            .and_then(|(_, at)| at.parse::<i64>().ok());
        let row = db::query!(
            "SELECT at, CASE WHEN at IS DISTINCT FROM {known} THEN look::text END FROM user_looks WHERE user_id = {id}"
        )
        .select_as::<(i64, Option<String>)>()
        .await?
        .pop();
        let (at, look) = row.unwrap_or_default();
        if known == Some(at) {
            return Ok(None);
        }
        let look = match look.map(|text| serde_json::from_str(&text)).transpose() {
            Ok(look) => look,
            Err(_) => return Ok(None),
        };
        Ok(Some(Self { user, at, look }))
    }
}

/// What became of a save.
#[derive(Debug, Default)]
pub struct Saved {
    /// Since when the account has the choice that was sent. `None` when it was not saved.
    pub at: Option<i64>,
    /// Another device chose something since `over`.
    pub refused: bool,
    /// The list has no room for these. A choice that shows one of them is not saved.
    pub full: Vec<Key>,
    /// Changes of themes that are there, refused together with the choice.
    pub held: Vec<Key>,
}

/// Saves what a browser sends: the choice, what was done with own themes, or both. All of it is one step for
/// everybody else, so the theme that shows and the same one in the list never differ.
///
/// With `over` the choice is only saved when nobody saved another one since that moment. When somebody did, new themes
/// still go into the list, because nothing is lost by them. A change or a removal does not: it would write over what the
/// other device did. Without `over` the last press wins. A request from before the account got another owner saves
/// nothing more.
pub async fn save(user: &User, look: Option<&Look>, changes: &[Change], over: Option<i64>) -> laravel::Result<Saved> {
    let text = look.map(serde_json::to_string).transpose()?;
    db::transaction(async |_| {
        // Everything that writes here holds this lock, so two devices are here one after the other.
        let user = user.lock_for_security().await?;
        let id = i64::try_from(user.id)?;
        let now = db::query!("SELECT at FROM user_looks WHERE user_id = {id}")
            .select_as::<i64>()
            .await?
            .pop();
        let mut saved = Saved {
            refused: over.is_some() && now.is_some() && now != over,
            ..Saved::default()
        };
        change_themes(id, changes, &mut saved).await?;
        let homeless = look.is_some_and(|look| look.own_keys().any(|key| saved.full.contains(key)));
        if let (Some(text), false, false) = (&text, saved.refused, homeless) {
            saved.at = Some(write(id, Some(text)).await?);
        }
        Ok(saved)
    })
    .await
}

/// The account starts over with another owner, and this was the choice of the one before. The row stays, with a new
/// time and no look: a browser that still has the old theme sees that it is over.
pub async fn forget(user: &User) -> laravel::Result<()> {
    let id = i64::try_from(user.id)?;
    write(id, None).await?;
    db::query!("DELETE FROM user_themes WHERE user_id = {id}")
        .delete()
        .await?;
    Ok(())
}

async fn write(id: i64, look: Option<&str>) -> laravel::Result<i64> {
    db::query!(
        "INSERT INTO user_looks (user_id, look, at)
         VALUES ({id}, {look}::text::jsonb, (extract(epoch FROM clock_timestamp()) * 1000)::bigint)
         ON CONFLICT (user_id) DO UPDATE
         SET look = EXCLUDED.look, at = GREATEST(EXCLUDED.at, user_looks.at + 1)
         RETURNING at"
    )
    .select_as::<i64>()
    .await?
    .pop()
    .ok_or_else(|| laravel::abort(500))
}

/// So many own themes at most. The page says the same number.
pub const MOST_THEMES: usize = 20;

/// The themes that this person made or imported, the oldest first. One from a later version is left out here.
pub async fn themes(user: &User) -> laravel::Result<Vec<OwnTheme>> {
    let id = i64::try_from(user.id)?;
    let rows = db::query!(
        "SELECT (theme || jsonb_build_object('key', key))::text FROM user_themes WHERE user_id = {id} ORDER BY id"
    )
    .select_as::<String>()
    .await?;
    Ok(rows.iter().filter_map(|row| serde_json::from_str(row).ok()).collect())
}

/// What a browser did with own themes, one after the other. The account is locked, so the number counts.
async fn change_themes(id: i64, changes: &[Change], saved: &mut Saved) -> laravel::Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut kept: HashSet<String> = db::query!("SELECT key FROM user_themes WHERE user_id = {id}")
        .select_as::<String>()
        .await?
        .into_iter()
        .collect();
    // Removals first, whatever the order was: they make the room for the others.
    let (gone, rest): (Vec<_>, Vec<_>) = changes.iter().partition(|change| change.theme.is_none());
    for Change { key, theme, add } in gone.into_iter().chain(rest) {
        let known = kept.contains(&key.0);
        if known && *add {
            continue;
        }
        if known && saved.refused {
            saved.held.push(key.clone());
            continue;
        }
        let Some(theme) = theme else {
            db::query!("DELETE FROM user_themes WHERE user_id = {id} AND key = {key.0}")
                .delete()
                .await?;
            kept.remove(&key.0);
            continue;
        };
        if !known && kept.len() >= MOST_THEMES {
            saved.full.push(key.clone());
            continue;
        }
        let theme = serde_json::to_string(theme)?;
        db::query!(
            "INSERT INTO user_themes (user_id, key, theme) VALUES ({id}, {key.0}, {theme}::text::jsonb)
             ON CONFLICT (user_id, key) DO UPDATE SET theme = EXCLUDED.theme"
        )
        .statement()
        .await?;
        kept.insert(key.0.clone());
    }
    Ok(())
}
