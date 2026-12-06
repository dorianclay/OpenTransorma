//! The app icon's art and how it is drawn at any size, with any crate colour and tile.
//!
//! The art is option A of the logo round (#155): a 32×32 pixel-art milk crate of
//! records, kept in `icons/source/crate-icon.json`. Its crate pixels name a role (lit
//! top, left and right faces, inner wall, holes, outline) and are painted with a crate
//! palette; its record pixels always keep their own colours. The preset crates keep their
//! hand-picked palettes; a custom colour gets the same shades derived from it in HSL.
//!
//! Pure: no Tauri, no platform code. Rendering is pixel art, so it is scaled
//! nearest-neighbour (by a whole number where the size allows); below 32 pixels it is
//! averaged down instead, so the small sizes stay legible.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// The source of truth for the icon's pixels and the preset crate palettes.
const SOURCE: &str = include_str!("../../icons/source/crate-icon.json");

/// The art's width and height, in pixels.
pub const ART: usize = 32;

/// An sRGB colour.
pub type Rgb = [u8; 3];

/// An RGBA pixel, straight (not premultiplied) alpha.
type Rgba = [u8; 4];

/// The shades a crate is painted with, one per role in the source grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CratePalette {
    /// The lit rim on top.
    pub light: Rgb,
    /// The left face: the crate's own colour.
    pub mid: Rgb,
    /// The right face, in shade.
    pub dark: Rgb,
    /// The inside of the back walls.
    pub inner: Rgb,
    /// The holes in the walls.
    pub hole: Rgb,
    pub outline: Rgb,
}

/// The crate's colour: a preset, or any colour (its shades derived from it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum CrateColour {
    #[default]
    Blue,
    Red,
    Yellow,
    Black,
    Green,
    Custom(Rgb),
}

/// The tile's colour: a preset, or any colour. Tiles have a gentle top-to-bottom
/// gradient, lighter at the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum TileColour {
    /// The logo round's option D tile.
    Orange,
    White,
    Charcoal,
    SkyBlue,
    Pink,
    Custom(Rgb),
}

/// What the app icon looks like on this device. The default is the bundled icon: a blue
/// crate, no tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppIconSettings {
    pub crate_colour: CrateColour,
    /// `None`: the crate alone, on a transparent background.
    pub tile: Option<TileColour>,
}

impl AppIconSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub const CRATE_PRESETS: [CrateColour; 5] = [
    CrateColour::Blue,
    CrateColour::Red,
    CrateColour::Yellow,
    CrateColour::Black,
    CrateColour::Green,
];

pub const TILE_PRESETS: [TileColour; 5] = [
    TileColour::Orange,
    TileColour::White,
    TileColour::Charcoal,
    TileColour::SkyBlue,
    TileColour::Pink,
];

impl CrateColour {
    /// The name settings use: the preset's, or `#rrggbb`.
    pub fn name(&self) -> String {
        match self {
            Self::Blue => "blue".into(),
            Self::Red => "red".into(),
            Self::Yellow => "yellow".into(),
            Self::Black => "black".into(),
            Self::Green => "green".into(),
            Self::Custom(rgb) => hex(*rgb),
        }
    }

    pub fn palette(&self) -> CratePalette {
        match self {
            Self::Custom(rgb) => derive_crate_palette(*rgb),
            preset => *source()
                .crates
                .get(preset.name().as_str())
                .expect("every preset crate is in the source"),
        }
    }
}

impl TryFrom<String> for CrateColour {
    type Error = String;
    fn try_from(name: String) -> Result<Self, String> {
        Ok(match name.as_str() {
            "blue" => Self::Blue,
            "red" => Self::Red,
            "yellow" => Self::Yellow,
            "black" => Self::Black,
            "green" => Self::Green,
            other => Self::Custom(parse_hex(other)?),
        })
    }
}

impl From<CrateColour> for String {
    fn from(c: CrateColour) -> String {
        c.name()
    }
}

impl TileColour {
    pub fn name(&self) -> String {
        match self {
            Self::Orange => "orange".into(),
            Self::White => "white".into(),
            Self::Charcoal => "charcoal".into(),
            Self::SkyBlue => "skyBlue".into(),
            Self::Pink => "pink".into(),
            Self::Custom(rgb) => hex(*rgb),
        }
    }

    /// The tile's colours at its top and bottom edges.
    pub fn gradient(&self) -> (Rgb, Rgb) {
        match self {
            // Option D's tile, from its lightest band to its darkest.
            Self::Orange => ([0xff, 0xb3, 0x5c], [0xf2, 0x6a, 0x3a]),
            Self::White => ([0xff, 0xff, 0xff], [0xe8, 0xe4, 0xdc]),
            Self::Charcoal => ([0x52, 0x52, 0x5c], [0x26, 0x26, 0x2c]),
            Self::SkyBlue => ([0xa8, 0xdc, 0xff], [0x4f, 0xa6, 0xee]),
            Self::Pink => ([0xff, 0xc2, 0xd6], [0xf0, 0x70, 0x9c]),
            Self::Custom(rgb) => {
                let (h, s, l) = to_hsl(*rgb);
                (from_hsl(h, s, l + (1.0 - l) * 0.3), *rgb)
            }
        }
    }
}

impl TryFrom<String> for TileColour {
    type Error = String;
    fn try_from(name: String) -> Result<Self, String> {
        Ok(match name.as_str() {
            "orange" => Self::Orange,
            "white" => Self::White,
            "charcoal" => Self::Charcoal,
            "skyBlue" => Self::SkyBlue,
            "pink" => Self::Pink,
            other => Self::Custom(parse_hex(other)?),
        })
    }
}

impl From<TileColour> for String {
    fn from(c: TileColour) -> String {
        c.name()
    }
}

pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `#rrggbb` (either case).
pub fn parse_hex(s: &str) -> Result<Rgb, String> {
    let digits = s
        .strip_prefix('#')
        .filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| format!("not a colour: {s:?}"))?;
    let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).expect("checked hex digits");
    Ok([byte(0), byte(2), byte(4)])
}

// ---- The source ----

#[derive(Deserialize)]
struct SourceFile {
    size: usize,
    roles: HashMap<char, String>,
    records: HashMap<char, String>,
    crates: HashMap<String, HashMap<String, String>>,
    rows: Vec<String>,
}

/// One pixel of the source grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Clear,
    Crate(Role),
    Fixed(Rgb),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Light,
    Mid,
    Dark,
    Inner,
    Hole,
    Outline,
}

const ROLES: [(Role, &str); 6] = [
    (Role::Light, "light"),
    (Role::Mid, "mid"),
    (Role::Dark, "dark"),
    (Role::Inner, "inner"),
    (Role::Hole, "hole"),
    (Role::Outline, "outline"),
];

struct Source {
    cells: Vec<Cell>,
    crates: HashMap<String, CratePalette>,
}

fn source() -> &'static Source {
    static SOURCE_ART: OnceLock<Source> = OnceLock::new();
    SOURCE_ART.get_or_init(|| parse_source(SOURCE).expect("icons/source/crate-icon.json is valid"))
}

fn parse_source(text: &str) -> Result<Source, String> {
    let file: SourceFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if file.size != ART || file.rows.len() != ART {
        return Err(format!("the art must be {ART}×{ART}"));
    }
    let role_named = |name: &str| {
        ROLES
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(r, _)| *r)
            .ok_or_else(|| format!("unknown role {name:?}"))
    };
    let mut cells = Vec::with_capacity(ART * ART);
    for row in &file.rows {
        if row.chars().count() != ART {
            return Err(format!("row {row:?} is not {ART} pixels wide"));
        }
        for ch in row.chars() {
            cells.push(if ch == '.' {
                Cell::Clear
            } else if let Some(role) = file.roles.get(&ch) {
                Cell::Crate(role_named(role)?)
            } else if let Some(colour) = file.records.get(&ch) {
                Cell::Fixed(parse_hex(colour)?)
            } else {
                return Err(format!("no colour for {ch:?}"));
            });
        }
    }
    let mut crates = HashMap::new();
    for (name, shades) in &file.crates {
        let shade = |role: &str| {
            shades
                .get(role)
                .ok_or_else(|| format!("crate {name:?} has no {role}"))
                .and_then(|h| parse_hex(h))
        };
        crates.insert(
            name.clone(),
            CratePalette {
                light: shade("light")?,
                mid: shade("mid")?,
                dark: shade("dark")?,
                inner: shade("inner")?,
                hole: shade("hole")?,
                outline: shade("outline")?,
            },
        );
    }
    for preset in CRATE_PRESETS {
        if !crates.contains_key(preset.name().as_str()) {
            return Err(format!("no palette for the {} crate", preset.name()));
        }
    }
    Ok(Source { cells, crates })
}

// ---- Colour ----

/// Hue in degrees, saturation and lightness 0 to 1.
fn to_hsl([r, g, b]: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = [r, g, b].map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// A crate palette for any colour, shaded the way the presets are: the colour is the
/// left face; the lit top is lighter and a little more saturated; the right face, the
/// inner walls, the holes and the outline are darker in steps. The steps were measured
/// from the presets. A very dark colour is shaded as if a little lighter, so its holes
/// and outline still show.
pub fn derive_crate_palette(mid: Rgb) -> CratePalette {
    let (h, s, l) = to_hsl(mid);
    let base = l.max(0.2);
    CratePalette {
        light: from_hsl(h, (s * 1.25).min(1.0), l + (1.0 - l) * 0.35),
        mid,
        dark: from_hsl(h, s, base * 0.74),
        inner: from_hsl(h, s, base * 0.55),
        hole: from_hsl(h, s, base * 0.27),
        outline: from_hsl(h, s, base * 0.2),
    }
}

// ---- Drawing ----

/// The 32×32 art painted with `palette`, RGBA.
pub fn art(palette: &CratePalette) -> Vec<Rgba> {
    source()
        .cells
        .iter()
        .map(|cell| match cell {
            Cell::Clear => [0, 0, 0, 0],
            Cell::Fixed([r, g, b]) => [*r, *g, *b, 255],
            Cell::Crate(role) => {
                let [r, g, b] = match role {
                    Role::Light => palette.light,
                    Role::Mid => palette.mid,
                    Role::Dark => palette.dark,
                    Role::Inner => palette.inner,
                    Role::Hole => palette.hole,
                    Role::Outline => palette.outline,
                };
                [r, g, b, 255]
            }
        })
        .collect()
}

/// The tile's margin on each side of the canvas: macOS's standard 100 of 1024.
pub fn tile_margin(size: u32) -> u32 {
    (f64::from(size) * 100.0 / 1024.0).round() as u32
}

/// The tile's corner radius, as a share of the tile's side (macOS's rounded square).
const TILE_RADIUS: f64 = 0.225;

/// How much of the tile's side the crate's 32×32 art may take.
const CRATE_ON_TILE: f64 = 0.8;

/// The icon at `size`×`size`, RGBA, straight alpha, rows top to bottom.
pub fn render(settings: &AppIconSettings, size: u32) -> Vec<u8> {
    let n = size as usize;
    let mut canvas = vec![[0u8; 4]; n * n];
    let art = art(&settings.crate_colour.palette());
    match settings.tile {
        None => draw_art(&mut canvas, n, &art, 0, 0, n),
        Some(tile) => {
            let margin = tile_margin(size) as usize;
            let side = n.saturating_sub(2 * margin);
            draw_tile(&mut canvas, n, margin, side, tile.gradient());
            // Centred exactly: the room and the canvas differ by an even number.
            let mut room = ((side as f64) * CRATE_ON_TILE).round() as usize;
            room -= (n - room) % 2;
            let at = (n - room) / 2;
            draw_art(&mut canvas, n, &art, at, at, room);
        }
    }
    canvas.into_iter().flatten().collect()
}

/// Source-over.
fn blend(dst: &mut Rgba, src: [f64; 4]) {
    // `src` is premultiplied, 0 to 1.
    let [sr, sg, sb, sa] = src;
    if sa <= 0.0 {
        return;
    }
    let da = f64::from(dst[3]) / 255.0;
    let d = [dst[0], dst[1], dst[2]].map(|c| f64::from(c) / 255.0 * da);
    let oa = sa + da * (1.0 - sa);
    let out = [sr, sg, sb]
        .iter()
        .zip(d)
        .map(|(s, d)| (s + d * (1.0 - sa)) / oa)
        .collect::<Vec<_>>();
    let byte = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    *dst = [byte(out[0]), byte(out[1]), byte(out[2]), byte(oa)];
}

fn premultiplied(p: Rgba) -> [f64; 4] {
    let a = f64::from(p[3]) / 255.0;
    [
        f64::from(p[0]) / 255.0 * a,
        f64::from(p[1]) / 255.0 * a,
        f64::from(p[2]) / 255.0 * a,
        a,
    ]
}

/// Draws the art into the `room`×`room` square at (`x0`, `y0`).
fn draw_art(canvas: &mut [Rgba], n: usize, art: &[Rgba], x0: usize, y0: usize, room: usize) {
    if room == 0 {
        return;
    }
    if room >= ART * 4 || room.is_multiple_of(ART) {
        // Whole pixels, centred: every art pixel the same size.
        let k = room / ART;
        let off = (room - k * ART) / 2;
        for y in 0..k * ART {
            for x in 0..k * ART {
                let p = art[(y / k) * ART + x / k];
                blend(
                    &mut canvas[(y0 + off + y) * n + x0 + off + x],
                    premultiplied(p),
                );
            }
        }
    } else if room > ART {
        // Nearest-neighbour to fill the room exactly.
        for y in 0..room {
            for x in 0..room {
                let sx = x * ART / room;
                let sy = y * ART / room;
                blend(
                    &mut canvas[(y0 + y) * n + x0 + x],
                    premultiplied(art[sy * ART + sx]),
                );
            }
        }
    } else {
        // Averaged down (area-weighted), so nothing small vanishes.
        let scale = ART as f64 / room as f64;
        let weights = |i: usize| -> Vec<(usize, f64)> {
            let (a, b) = (i as f64 * scale, (i + 1) as f64 * scale);
            (a.floor() as usize..(b.ceil() as usize).min(ART))
                .map(|s| (s, (b.min(s as f64 + 1.0) - a.max(s as f64)).max(0.0)))
                .filter(|(_, w)| *w > 0.0)
                .collect()
        };
        for y in 0..room {
            let wy = weights(y);
            for x in 0..room {
                let wx = weights(x);
                let mut sum = [0.0; 4];
                for &(sy, fy) in &wy {
                    for &(sx, fx) in &wx {
                        let p = premultiplied(art[sy * ART + sx]);
                        for c in 0..4 {
                            sum[c] += p[c] * fx * fy;
                        }
                    }
                }
                let area = scale * scale;
                blend(&mut canvas[(y0 + y) * n + x0 + x], sum.map(|v| v / area));
            }
        }
    }
}

/// A rounded square, `side` wide at (`at`, `at`), antialiased, with a vertical gradient.
fn draw_tile(canvas: &mut [Rgba], n: usize, at: usize, side: usize, (top, bottom): (Rgb, Rgb)) {
    if side == 0 {
        return;
    }
    let s = side as f64;
    let r = s * TILE_RADIUS;
    const SUB: usize = 4;
    for y in 0..side {
        let t = (y as f64 + 0.5) / s;
        let colour: [f64; 3] = std::array::from_fn(|c| {
            (f64::from(top[c]) * (1.0 - t) + f64::from(bottom[c]) * t) / 255.0
        });
        for x in 0..side {
            let mut inside = 0;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let px = x as f64 + (sx as f64 + 0.5) / SUB as f64;
                    let py = y as f64 + (sy as f64 + 0.5) / SUB as f64;
                    let cx = px.clamp(r, s - r);
                    let cy = py.clamp(r, s - r);
                    if (px - cx).powi(2) + (py - cy).powi(2) <= r * r {
                        inside += 1;
                    }
                }
            }
            let a = inside as f64 / (SUB * SUB) as f64;
            blend(
                &mut canvas[(at + y) * n + at + x],
                [colour[0] * a, colour[1] * a, colour[2] * a, a],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    /// Option A as the logo round exported it (each pixel's colour, no roles).
    fn option_a() -> Vec<Rgba> {
        #[derive(Deserialize)]
        struct Exported {
            palette: HashMap<char, String>,
            rows: Vec<String>,
        }
        let file: Exported =
            serde_json::from_str(include_str!("../../icons/source/option-a.json")).unwrap();
        file.rows
            .iter()
            .flat_map(|row| row.chars())
            .map(|ch| match file.palette.get(&ch) {
                None => [0, 0, 0, 0],
                Some(h) => {
                    let [r, g, b] = parse_hex(h).unwrap();
                    [r, g, b, 255]
                }
            })
            .collect()
    }

    #[test]
    fn the_source_is_valid() {
        parse_source(SOURCE).unwrap();
        assert_eq!(source().cells.len(), ART * ART);
    }

    #[test]
    fn the_blue_crate_is_option_a_pixel_for_pixel() {
        assert_eq!(art(&CrateColour::Blue.palette()), option_a());
        // And so is the icon drawn at the art's own size.
        let rendered = render(&AppIconSettings::default(), 32);
        let expected: Vec<u8> = option_a().into_iter().flatten().collect();
        assert_eq!(rendered, expected);
    }

    #[test]
    fn presets_keep_their_hand_picked_palettes() {
        // The logo round's colourways (crate.py), not derived shades.
        assert_eq!(
            CrateColour::Red.palette(),
            CratePalette {
                light: [0xff, 0x6a, 0x5c],
                mid: [0xe0, 0x36, 0x2b],
                dark: [0xa8, 0x23, 0x1d],
                inner: [0x7e, 0x1a, 0x16],
                hole: [0x3a, 0x0a, 0x08],
                outline: [0x2a, 0x07, 0x06],
            }
        );
        assert_eq!(CrateColour::Green.palette().mid, [0x2f, 0xb5, 0x4a]);
        assert_eq!(CrateColour::Yellow.palette().mid, [0xf5, 0xb8, 0x00]);
        assert_eq!(CrateColour::Black.palette().mid, [0x45, 0x4b, 0x59]);
    }

    #[test]
    fn a_preset_swaps_only_the_crate() {
        let blue = art(&CrateColour::Blue.palette());
        let red = art(&CrateColour::Red.palette());
        let (b, r) = (CrateColour::Blue.palette(), CrateColour::Red.palette());
        let swap = [
            (b.light, r.light),
            (b.mid, r.mid),
            (b.dark, r.dark),
            (b.inner, r.inner),
            (b.hole, r.hole),
            (b.outline, r.outline),
        ];
        for (bp, rp) in blue.iter().zip(&red) {
            let rgb = [bp[0], bp[1], bp[2]];
            match swap.iter().find(|(from, _)| *from == rgb) {
                Some((_, to)) => assert_eq!(&[to[0], to[1], to[2], 255], rp),
                None => assert_eq!(bp, rp, "a record's pixel changed"),
            }
        }
    }

    #[test]
    fn hsl_round_trips() {
        for rgb in [
            [0x2f, 0x5f, 0xe0],
            [0, 0, 0],
            [255, 255, 255],
            [0x80, 0x10, 0xc0],
        ] {
            let (h, s, l) = to_hsl(rgb);
            assert_eq!(from_hsl(h, s, l), rgb);
        }
    }

    #[test]
    fn a_custom_colour_is_shaded_like_the_presets() {
        for preset in [CrateColour::Blue, CrateColour::Red, CrateColour::Green] {
            let hand = preset.palette();
            let derived = derive_crate_palette(hand.mid);
            assert_eq!(derived.mid, hand.mid);
            for (d, h) in [
                (derived.light, hand.light),
                (derived.dark, hand.dark),
                (derived.inner, hand.inner),
                (derived.hole, hand.hole),
                (derived.outline, hand.outline),
            ] {
                let (dl, hl) = (to_hsl(d).2, to_hsl(h).2);
                assert!(
                    (dl - hl).abs() < 0.05,
                    "{preset:?}: {} vs {}",
                    hex(d),
                    hex(h)
                );
            }
        }
    }

    #[test]
    fn derived_shades_keep_the_hue_and_step_down_in_lightness() {
        let p = derive_crate_palette([0x8a, 0x3f, 0xd1]);
        let hue = to_hsl(p.mid).0;
        let shades = [p.light, p.mid, p.dark, p.inner, p.hole, p.outline];
        for pair in shades.windows(2) {
            assert!(to_hsl(pair[0]).2 > to_hsl(pair[1]).2);
        }
        for shade in shades {
            assert!((to_hsl(shade).0 - hue).abs() < 4.0, "{}", hex(shade));
        }
        // Black still has holes and an outline that show.
        let black = derive_crate_palette([0, 0, 0]);
        assert!(to_hsl(black.dark).2 > to_hsl(black.hole).2);
    }

    #[test]
    fn renders_at_any_size() {
        let tiled = AppIconSettings {
            crate_colour: CrateColour::Custom([0x12, 0x34, 0x56]),
            tile: Some(TileColour::Pink),
        };
        for size in [16, 24, 32, 44, 48, 64, 107, 128, 256, 310, 512, 1024] {
            assert_eq!(
                render(&AppIconSettings::default(), size).len(),
                (size * size * 4) as usize
            );
            assert_eq!(render(&tiled, size).len(), (size * size * 4) as usize);
        }
    }

    #[test]
    fn large_sizes_are_whole_art_pixels() {
        let img = render(&AppIconSettings::default(), 1024);
        let art = option_a();
        for y in 0..1024 {
            for x in 0..1024 {
                let a = art[(y / 32) as usize * ART + (x / 32) as usize];
                assert_eq!(px(&img, 1024, x, y), a);
            }
        }
    }

    #[test]
    fn the_tile_has_the_standard_margin_and_the_crate_sits_inside_it() {
        let settings = AppIconSettings {
            crate_colour: CrateColour::Blue,
            tile: Some(TileColour::Orange),
        };
        let img = render(&settings, 1024);
        assert_eq!(tile_margin(1024), 100);
        // Outside the tile: clear.
        assert_eq!(px(&img, 1024, 99, 512)[3], 0);
        assert_eq!(px(&img, 1024, 512, 99)[3], 0);
        assert_eq!(px(&img, 1024, 924, 512)[3], 0);
        // The corners are rounded.
        assert_eq!(px(&img, 1024, 101, 101)[3], 0);
        // Just inside the edge, between the tile's edge and the crate: the tile.
        let (top, bottom) = TileColour::Orange.gradient();
        let edge = px(&img, 1024, 101, 512);
        assert_eq!(edge[3], 255);
        for c in 0..3 {
            let (lo, hi) = (top[c].min(bottom[c]), top[c].max(bottom[c]));
            assert!((lo..=hi).contains(&edge[c]));
        }
        // The crate: 32 art pixels of 20, centred (its outline's left end on row 16).
        assert_eq!(px(&img, 1024, 192 + 2 * 20, 192 + 16 * 20), {
            let [r, g, b] = CrateColour::Blue.palette().outline;
            [r, g, b, 255]
        });
        // Small sizes keep the margin too.
        let small = render(&settings, 32);
        assert_eq!(tile_margin(32), 3);
        assert_eq!(px(&small, 32, 2, 16)[3], 0);
        assert_eq!(px(&small, 32, 3, 16)[3], 255);
        // Between the tile's edge and the crate there is only tile.
        assert_eq!(px(&img, 1024, 150, 512), px(&img, 1024, 105, 512));
    }

    #[test]
    fn settings_are_kept_by_name() {
        let default = serde_json::to_value(AppIconSettings::default()).unwrap();
        assert_eq!(
            default,
            serde_json::json!({ "crateColour": "blue", "tile": null })
        );
        let custom: AppIconSettings = serde_json::from_value(
            serde_json::json!({ "crateColour": "#A0b1C2", "tile": "skyBlue" }),
        )
        .unwrap();
        assert_eq!(custom.crate_colour, CrateColour::Custom([0xa0, 0xb1, 0xc2]));
        assert_eq!(custom.tile, Some(TileColour::SkyBlue));
        assert_eq!(
            serde_json::to_value(custom).unwrap(),
            serde_json::json!({ "crateColour": "#a0b1c2", "tile": "skyBlue" })
        );
        for bad in ["purple", "#12345", "#1234567", "123456", "#gggggg"] {
            assert!(serde_json::from_value::<CrateColour>(serde_json::json!(bad)).is_err());
        }
    }
}
