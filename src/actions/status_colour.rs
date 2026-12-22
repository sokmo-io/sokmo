//! The one colour an owner gives a status page. Everything made from it stays readable: links move
//! lighter or darker until they do, and grounds take its hue only.

use std::fmt;

/// The panel's own greys, as in `status-page.css`.
pub struct Greys {
    pub canvas: Colour,
    pub panel: Colour,
    pub line: Colour,
}

pub const LIGHT: Greys = Greys {
    canvas: Colour(0xf3, 0xf4, 0xf6),
    panel: Colour(0xff, 0xff, 0xff),
    line: Colour(0xe3, 0xe5, 0xea),
};
pub const DARK: Greys = Greys {
    canvas: Colour(0x07, 0x08, 0x0a),
    panel: Colour(0x0e, 0x10, 0x14),
    line: Colour(0x1f, 0x23, 0x2b),
};

const WHITE: Colour = Colour(0xff, 0xff, 0xff);
const BLACK: Colour = Colour(0, 0, 0);
const INK: Colour = Colour(0x12, 0x15, 0x1a);

/// The contrast text needs, by WCAG AA. Thin letters on black need a little more to look as strong.
const ON_LIGHT: f64 = 4.5;
const ON_DARK: f64 = 5.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour(pub u8, pub u8, pub u8);

impl fmt::Display for Colour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Colour {
    /// Only `#rrggbb`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
        let mut rgb = [0; 3];
        hex::decode_to_slice(digits, &mut rgb).ok()?;
        Some(Self(rgb[0], rgb[1], rgb[2]))
    }

    fn linear(self) -> [f64; 3] {
        [self.0, self.1, self.2].map(|channel| {
            let channel = f64::from(channel) / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        })
    }

    pub fn luminance(self) -> f64 {
        let [red, green, blue] = self.linear();
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }

    pub fn contrast(self, other: Self) -> f64 {
        ratio(self.luminance(), other.luminance())
    }
}

/// The WCAG contrast of two luminances, 1 to 21.
pub fn ratio(one: f64, other: f64) -> f64 {
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// OKLab: a step in `lightness` looks the same for every hue.
#[derive(Clone, Copy)]
struct Lab {
    lightness: f64,
    a: f64,
    b: f64,
}

impl From<Colour> for Lab {
    fn from(colour: Colour) -> Self {
        let [r, g, b] = colour.linear();
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        Self {
            lightness: 0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
            a: 1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
            b: 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
        }
    }
}

impl Lab {
    fn chroma(self) -> f64 {
        self.a.hypot(self.b)
    }

    /// The nearest colour a screen can show, with less chroma but the same lightness and hue.
    fn to_colour(self) -> Colour {
        (0..=100)
            .find_map(|step| {
                let keep = 1.0 - f64::from(step) / 100.0;
                let (a, b) = (self.a * keep, self.b * keep);
                let l = (self.lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
                let m = (self.lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
                let s = (self.lightness - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
                let rgb = [
                    4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
                    -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
                    -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
                ];
                rgb.iter().all(|channel| (-0.0001..=1.0001).contains(channel)).then(|| {
                    let [red, green, blue] = rgb.map(|channel| {
                        let channel = channel.clamp(0.0, 1.0);
                        let shown = if channel <= 0.003_130_8 {
                            12.92 * channel
                        } else {
                            1.055 * channel.powf(1.0 / 2.4) - 0.055
                        };
                        (shown * 255.0).round() as u8
                    });
                    Colour(red, green, blue)
                })
            })
            .unwrap_or(if self.lightness > 0.5 { WHITE } else { BLACK })
    }
}

/// `ground` with the hue of `accent`. Its lightness stays, so the text on it stays as readable.
fn tint(ground: Colour, accent: Colour, chroma: f64) -> Colour {
    let accent = Lab::from(accent);
    // A grey has no hue to give.
    if accent.chroma() < 0.02 {
        return ground;
    }
    let ground = Lab::from(ground);
    let part = chroma / accent.chroma();
    Lab {
        a: ground.a + accent.a * part,
        b: ground.b + accent.b * part,
        ..ground
    }
    .to_colour()
}

/// `colour`, moved only as far as it needs to be read on every one of `grounds`.
fn readable(colour: Colour, grounds: [Colour; 2], step: f64, least: f64) -> Colour {
    let enough = |colour: Colour| grounds.iter().all(|ground| colour.contrast(*ground) >= least);
    let mut lab = Lab::from(colour);
    let mut moved = colour;
    while !enough(moved) && (0.0..=1.0).contains(&lab.lightness) {
        lab.lightness += step;
        moved = lab.to_colour();
    }
    moved
}

/// What one mode of the page uses.
#[derive(Clone, Copy, Debug)]
struct Side {
    canvas: Colour,
    panel: Colour,
    line: Colour,
    link: Colour,
}

#[derive(Clone, Copy, Debug)]
pub struct Brand {
    accent: Colour,
    on_accent: Colour,
    light: Side,
    dark: Side,
}

impl Brand {
    pub fn new(accent: Colour) -> Self {
        let canvas = tint(LIGHT.canvas, accent, 0.006);
        let light = Side {
            canvas,
            panel: LIGHT.panel,
            line: tint(LIGHT.line, accent, 0.008),
            link: readable(accent, [canvas, LIGHT.panel], -0.005, ON_LIGHT),
        };
        let (canvas, panel) = (tint(DARK.canvas, accent, 0.010), tint(DARK.panel, accent, 0.010));
        let dark = Side {
            canvas,
            panel,
            line: tint(DARK.line, accent, 0.014),
            link: readable(accent, [canvas, panel], 0.005, ON_DARK),
        };
        // On a few middle colours neither is enough. Black or white always is.
        let on_accent = [WHITE, INK]
            .into_iter()
            .max_by(|one, other| one.contrast(accent).total_cmp(&other.contrast(accent)))
            .filter(|text| text.contrast(accent) >= ON_LIGHT)
            .unwrap_or(BLACK);
        Self {
            accent,
            on_accent,
            light,
            dark,
        }
    }

    /// The variables of `status-page.css` that the brand changes. States are not among them.
    pub fn css(&self, theme: crate::models::PageTheme) -> String {
        use crate::models::PageTheme;
        let side = |side: &Side| {
            format!(
                "--canvas:{};--panel:{};--line:{};--link:{link};--ring:{link}",
                side.canvas,
                side.panel,
                side.line,
                link = side.link
            )
        };
        let (light, dark) = (side(&self.light), side(&self.dark));
        let (brand, on_brand) = (self.accent, self.on_accent);
        // Twice, to win over the variables of the forced themes in the stylesheet.
        let root = ":root:root";
        match theme {
            PageTheme::System => format!(
                "{root}{{--brand:{brand};--on-brand:{on_brand};{light}}}\
                 @media (prefers-color-scheme:dark){{{root}{{{dark}}}}}"
            ),
            PageTheme::Light => format!("{root}{{--brand:{brand};--on-brand:{on_brand};{light}}}"),
            PageTheme::Dark => format!("{root}{{--brand:{brand};--on-brand:{on_brand};{dark}}}"),
        }
    }

    /// What we had to change, for the person who chose the colour.
    pub fn note(&self) -> Option<String> {
        let light = (self.light.link != self.accent).then(|| {
            format!(
                "Links use {} on light pages, because your colour is too light to read there.",
                self.light.link
            )
        });
        let dark = (self.dark.link != self.accent).then(|| {
            format!(
                "Links use {} on dark pages, because your colour is too dark to read there.",
                self.dark.link
            )
        });
        let notes: Vec<String> = [light, dark].into_iter().flatten().collect();
        (!notes.is_empty()).then(|| format!("{} The button uses your colour as it is.", notes.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FG_MUTED: (Colour, Colour) = (Colour(0x5e, 0x65, 0x73), Colour(0x8b, 0x93, 0xa3));
    const WARN: (Colour, Colour) = (Colour(0x8f, 0x5d, 0x00), Colour(0xe3, 0xb0, 0x55));

    #[test]
    fn only_six_digits_are_a_colour() {
        assert_eq!(Colour::parse("#0b5394"), Some(Colour(11, 83, 148)));
        assert_eq!(Colour::parse("#0B5394"), Some(Colour(11, 83, 148)));
        for text in [
            "",
            "#",
            "0b5394",
            "#0b539",
            "#0b53944",
            "#fff",
            "red",
            "#0b539g",
            "#+b5394",
            "#0b5394;}",
            "#é5394",
        ] {
            assert_eq!(Colour::parse(text), None, "{text}");
        }
    }

    #[test]
    fn every_colour_gives_a_page_that_can_be_read() {
        let mut colours: Vec<Colour> = [
            "#ffff00", "#ffffff", "#000000", "#ff0000", "#39ff14", "#808080", "#0b5394",
        ]
        .into_iter()
        .filter_map(Colour::parse)
        .collect();
        for red in (0..=255).step_by(51) {
            for green in (0..=255).step_by(51) {
                for blue in (0..=255).step_by(51) {
                    colours.push(Colour(red, green, blue));
                }
            }
        }
        for accent in colours {
            let brand = Brand::new(accent);
            assert!(brand.on_accent.contrast(accent) >= 4.5, "text on {accent}");
            for (side, least, texts) in [
                (brand.light, ON_LIGHT, [FG_MUTED.0, WARN.0]),
                (brand.dark, ON_DARK, [FG_MUTED.1, WARN.1]),
            ] {
                for ground in [side.canvas, side.panel] {
                    assert!(side.link.contrast(ground) >= least, "links of {accent} on {ground}");
                    for text in texts {
                        assert!(text.contrast(ground) >= 4.5, "{text} on {ground} of {accent}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_good_colour_is_used_as_it_is_and_a_moved_one_is_told() {
        use crate::models::PageTheme;
        let blue = Brand::new(Colour(11, 83, 148));
        assert_eq!(blue.light.link, blue.accent);
        let css = blue.css(PageTheme::System);
        assert!(css.starts_with(":root:root{--brand:#0b5394;--on-brand:#ffffff;"));
        assert!(css.contains("prefers-color-scheme:dark"));
        assert!(!blue.css(PageTheme::Light).contains("@media"));
        assert!(!css.contains("--ok") && !css.contains("--bad"));

        let yellow = Brand::new(Colour(255, 210, 0));
        assert_eq!(yellow.on_accent, INK);
        assert!(
            yellow
                .note()
                .is_some_and(|note| note.contains("too light") && !note.contains("too dark"))
        );
        // Grey has no hue, so the page keeps its own greys.
        assert_eq!(Brand::new(Colour(128, 128, 128)).light.canvas, LIGHT.canvas);
    }
}
