//! The theme that somebody chose, as resources/js/hooks/useTheme.ts keeps it in the browser. The page paints with
//! it before anything else runs, so it can hold known names and plain colours and nothing else.

use std::collections::BTreeMap;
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
    own: Option<Theme>,
    accent: Option<Hex>,
    /// The colours that the browser worked out from the choice. The first page on a new device needs them.
    paint: Paints,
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
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        struct $name(String);

        impl TryFrom<String> for $name {
            type Error = &'static str;

            fn try_from(text: String) -> Result<Self, Self::Error> {
                if $check(&text) { Ok(Self(text)) } else { Err($what) }
            }
        }
    };
}

checked!(Hex, is_hex, "not a colour");
checked!(Colour, is_colour, "not a colour");
checked!(Name, is_name, "not a name");
checked!(Token, is_token, "not a part of a theme");

/// `#1a2b3c`
fn is_hex(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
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

/// Saves the theme of the account, and says since when it is there. With `over` only when nobody saved another one
/// since that moment: `None` then. Without it the last press wins, on whatever device. A request from before the
/// account got another owner saves nothing more.
pub async fn save(user: &User, look: &Look, over: Option<i64>) -> laravel::Result<Option<i64>> {
    let look = serde_json::to_string(look)?;
    db::transaction(async |_| write(&user.lock_for_security().await?, Some(&look), over).await).await
}

/// The account starts over with another owner, and this was the choice of the one before. The row stays, with a new
/// time and no look: a browser that still has the old theme sees that it is over.
pub async fn forget(user: &User) -> laravel::Result<()> {
    write(user, None, None).await?;
    Ok(())
}

async fn write(user: &User, look: Option<&str>, over: Option<i64>) -> laravel::Result<Option<i64>> {
    let id = i64::try_from(user.id)?;
    Ok(db::query!(
        "INSERT INTO user_looks (user_id, look, at)
         VALUES ({id}, {look}::text::jsonb, (extract(epoch FROM clock_timestamp()) * 1000)::bigint)
         ON CONFLICT (user_id) DO UPDATE
         SET look = EXCLUDED.look, at = GREATEST(EXCLUDED.at, user_looks.at + 1)
         WHERE {over}::bigint IS NULL OR user_looks.at = {over}
         RETURNING at"
    )
    .select_as::<i64>()
    .await?
    .pop())
}
