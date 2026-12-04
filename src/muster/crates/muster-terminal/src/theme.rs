//! How a terminal looks in its own application (ADR 0376): an iTerm2
//! profile's or a Ghostty configuration's colours, font and cursor, as the
//! display-only `TerminalTheme` a client draws the shared grid with.

use std::path::{Path, PathBuf};

use muster_proto::v1::TerminalTheme;

/// `0x01RRGGBB`, the style encoding's RGB colour.
fn rgb(r: u8, g: u8, b: u8) -> u32 {
    0x0100_0000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

/// The iTerm2 profile keys a theme reads.
pub const ITERM2_KEYS: &[&str] = &[
    "Foreground Color",
    "Background Color",
    "Cursor Color",
    "Cursor Text Color",
    "Selection Color",
    "Bold Color",
    "Use Bright Bold",
    "Use Bold Color",
    "Normal Font",
    "Cursor Type",
    "Blinking Cursor",
    "Ansi 0 Color",
    "Ansi 1 Color",
    "Ansi 2 Color",
    "Ansi 3 Color",
    "Ansi 4 Color",
    "Ansi 5 Color",
    "Ansi 6 Color",
    "Ansi 7 Color",
    "Ansi 8 Color",
    "Ansi 9 Color",
    "Ansi 10 Color",
    "Ansi 11 Color",
    "Ansi 12 Color",
    "Ansi 13 Color",
    "Ansi 14 Color",
    "Ansi 15 Color",
];

/// An iTerm2 colour dictionary (`{"Red Component": 0.5, …}`, components 0–1).
fn iterm2_color(value: &serde_json::Value) -> u32 {
    let component = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_f64)
            .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    match (
        component("Red Component"),
        component("Green Component"),
        component("Blue Component"),
    ) {
        (Some(r), Some(g), Some(b)) => rgb(r, g, b),
        _ => 0,
    }
}

/// "Menlo-Regular 12" → ("Menlo-Regular", 12).
fn iterm2_font(value: &str) -> Option<(String, f32)> {
    let (name, size) = value.trim().rsplit_once(' ')?;
    let size: f32 = size.parse().ok()?;
    (!name.is_empty() && size > 0.0 && size < 200.0).then(|| (name.to_owned(), size))
}

/// The theme of an iTerm2 profile from `GetProfileProperty` key/JSON pairs.
/// Unknown or malformed values leave the field at the client default.
pub fn from_iterm2<'a>(properties: impl IntoIterator<Item = (&'a str, &'a str)>) -> TerminalTheme {
    let mut theme = TerminalTheme::default();
    let mut palette = [0u32; 16];
    let mut use_bold_color = None;
    for (key, json) in properties {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
            continue;
        };
        match key {
            "Foreground Color" => theme.foreground = iterm2_color(&value),
            "Background Color" => theme.background = iterm2_color(&value),
            "Cursor Color" => theme.cursor = iterm2_color(&value),
            "Cursor Text Color" => theme.cursor_text = iterm2_color(&value),
            "Selection Color" => theme.selection = iterm2_color(&value),
            "Bold Color" => theme.bold = iterm2_color(&value),
            "Use Bold Color" => use_bold_color = value.as_bool(),
            "Use Bright Bold" => theme.bold_is_bright = value.as_bool().unwrap_or(false),
            "Blinking Cursor" => theme.cursor_blink = value.as_bool().unwrap_or(false),
            "Cursor Type" => {
                theme.cursor_shape = match value.as_i64() {
                    Some(0) => "underline",
                    Some(1) => "bar",
                    _ => "block",
                }
                .into()
            }
            "Normal Font" => {
                if let Some((family, size)) = value.as_str().and_then(iterm2_font) {
                    theme.font_family = family;
                    theme.font_size = size;
                }
            }
            other => {
                if let Some(index) = other
                    .strip_prefix("Ansi ")
                    .and_then(|rest| rest.strip_suffix(" Color"))
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|n| *n < 16)
                {
                    palette[index] = iterm2_color(&value);
                }
            }
        }
    }
    if use_bold_color == Some(false) {
        theme.bold = 0;
    }
    theme.palette = trimmed_palette(palette);
    theme
}

/// The palette up to its last known entry; unknown entries in the middle
/// stay 0 (the client default for that index).
fn trimmed_palette(palette: [u32; 16]) -> Vec<u32> {
    let len = palette.iter().rposition(|c| *c != 0).map_or(0, |i| i + 1);
    palette[..len].to_vec()
}

/// `#rrggbb`, `rrggbb` or `#rgb`.
fn hex_color(value: &str) -> u32 {
    let hex = value.trim().trim_start_matches('#');
    // Byte slicing below needs one byte per character.
    if !hex.is_ascii() {
        return 0;
    }
    let channel = |s: &str| u8::from_str_radix(s, 16).ok();
    match hex.len() {
        6 => match (
            channel(&hex[0..2]),
            channel(&hex[2..4]),
            channel(&hex[4..6]),
        ) {
            (Some(r), Some(g), Some(b)) => rgb(r, g, b),
            _ => 0,
        },
        3 => match (
            channel(&hex[0..1]),
            channel(&hex[1..2]),
            channel(&hex[2..3]),
        ) {
            (Some(r), Some(g), Some(b)) => rgb(r * 17, g * 17, b * 17),
            _ => 0,
        },
        _ => 0,
    }
}

/// Ghostty's own defaults, for keys its configuration leaves unset.
fn ghostty_default() -> TerminalTheme {
    TerminalTheme {
        foreground: rgb(0xff, 0xff, 0xff),
        background: rgb(0x28, 0x2c, 0x34),
        font_size: 13.0,
        cursor_shape: "block".into(),
        ..Default::default()
    }
}

/// Apply one Ghostty `key = value` file (a configuration or a theme) to a
/// theme. Returns the `theme` it names, if any.
fn apply_ghostty(theme: &mut TerminalTheme, palette: &mut [u32; 16], text: &str) -> Option<String> {
    let mut named = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        match key {
            "background" => theme.background = hex_color(value),
            "foreground" => theme.foreground = hex_color(value),
            "cursor-color" => theme.cursor = hex_color(value),
            "cursor-text" => theme.cursor_text = hex_color(value),
            "selection-background" => theme.selection = hex_color(value),
            "font-family" if theme.font_family.is_empty() && !value.is_empty() => {
                theme.font_family = value.to_owned()
            }
            "font-size" => {
                if let Ok(size) = value.parse::<f32>() {
                    if size > 0.0 && size < 200.0 {
                        theme.font_size = size;
                    }
                }
            }
            "cursor-style" => {
                theme.cursor_shape = match value {
                    "bar" => "bar",
                    "underline" => "underline",
                    _ => "block",
                }
                .into()
            }
            "cursor-style-blink" => theme.cursor_blink = value != "false",
            "bold-is-bright" => theme.bold_is_bright = value == "true",
            "palette" => {
                if let Some((index, color)) = value.split_once('=') {
                    if let Ok(index) = index.trim().parse::<usize>() {
                        if index < 16 {
                            palette[index] = hex_color(color);
                        }
                    }
                }
            }
            "theme" => {
                // "light:A,dark:B" picks the dark variant; a plain name is used as is.
                let choice = value
                    .split(',')
                    .find_map(|part| part.trim().strip_prefix("dark:"))
                    .unwrap_or(value);
                named = Some(choice.trim().to_owned());
            }
            _ => {}
        }
    }
    named
}

/// Where Ghostty looks for its configuration, in load order.
pub fn ghostty_config_paths(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".config/ghostty/config"),
        home.join("Library/Application Support/com.mitchellh.ghostty/config"),
    ]
}

/// Where a named Ghostty theme may live.
fn ghostty_theme_paths(home: &Path, name: &str) -> Vec<PathBuf> {
    if name.contains('/') || name.contains("..") {
        return Vec::new();
    }
    vec![
        home.join(".config/ghostty/themes").join(name),
        PathBuf::from("/Applications/Ghostty.app/Contents/Resources/ghostty/themes").join(name),
    ]
}

/// The theme Ghostty draws with, from the configuration files on this host.
/// A theme file applies first, the configuration's own keys over it.
pub fn from_ghostty(home: &Path) -> TerminalTheme {
    const LIMIT: u64 = 256 * 1024;
    let read = |path: &Path| -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        (meta.is_file() && meta.len() <= LIMIT)
            .then(|| std::fs::read_to_string(path).ok())
            .flatten()
    };
    let configs: Vec<String> = ghostty_config_paths(home)
        .iter()
        .filter_map(|p| read(p))
        .collect();
    from_ghostty_text(&configs, |name| {
        ghostty_theme_paths(home, name).iter().find_map(|p| read(p))
    })
}

fn from_ghostty_text(
    configs: &[String],
    theme_file: impl Fn(&str) -> Option<String>,
) -> TerminalTheme {
    // Find the named theme first: configuration keys override it.
    let mut scratch = TerminalTheme::default();
    let mut scratch_palette = [0u32; 16];
    let mut named = None;
    for text in configs {
        if let Some(name) = apply_ghostty(&mut scratch, &mut scratch_palette, text) {
            named = Some(name);
        }
    }
    let mut theme = ghostty_default();
    let mut palette = [0u32; 16];
    if let Some(text) = named.as_deref().and_then(&theme_file) {
        apply_ghostty(&mut theme, &mut palette, &text);
    }
    // A theme's font keys do not apply; keep only what the configuration sets.
    theme.font_family.clear();
    for text in configs {
        apply_ghostty(&mut theme, &mut palette, text);
    }
    theme.palette = trimmed_palette(palette);
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_iterm2_profile() {
        let theme = from_iterm2([
            (
                "Background Color",
                r#"{"Red Component":0.0,"Green Component":0.168,"Blue Component":0.212,"Color Space":"sRGB"}"#,
            ),
            (
                "Foreground Color",
                r#"{"Red Component":1,"Green Component":1,"Blue Component":1}"#,
            ),
            (
                "Ansi 1 Color",
                r#"{"Red Component":1,"Green Component":0,"Blue Component":0}"#,
            ),
            ("Normal Font", r#""MesloLGS-NF-Regular 13""#),
            ("Cursor Type", "1"),
            ("Use Bright Bold", "true"),
            ("Use Bold Color", "false"),
            (
                "Bold Color",
                r#"{"Red Component":1,"Green Component":1,"Blue Component":0}"#,
            ),
            ("Ansi 9 Color", "not json"),
        ]);
        assert_eq!(theme.background, 0x0100_2b36);
        assert_eq!(theme.foreground, 0x01ff_ffff);
        assert_eq!(theme.palette, vec![0, 0x01ff_0000]);
        assert_eq!(
            (theme.font_family.as_str(), theme.font_size),
            ("MesloLGS-NF-Regular", 13.0)
        );
        assert_eq!(theme.cursor_shape, "bar");
        assert!(theme.bold_is_bright);
        assert_eq!(theme.bold, 0, "a disabled bold colour is not sent");
    }

    #[test]
    fn reads_a_ghostty_configuration_over_its_theme() {
        let config = "# comment\ntheme = light:Day,dark:Night\nbackground = #101010\npalette = 2=#00ff00\nfont-family = \"JetBrains Mono\"\nfont-size = 15\ncursor-style = underline\n".to_owned();
        let theme = from_ghostty_text(&[config], |name| {
            (name == "Night").then(|| "background = #000000\nforeground = #eeeeee\npalette = 1=#ff0000\nfont-family = Ignored\n".into())
        });
        assert_eq!(
            theme.background, 0x0110_1010,
            "configuration overrides the theme"
        );
        assert_eq!(
            theme.foreground, 0x01ee_eeee,
            "the theme fills what the configuration leaves"
        );
        assert_eq!(theme.palette, vec![0, 0x01ff_0000, 0x0100_ff00]);
        assert_eq!(
            (theme.font_family.as_str(), theme.font_size),
            ("JetBrains Mono", 15.0)
        );
        assert_eq!(theme.cursor_shape, "underline");
    }

    #[test]
    fn ghostty_defaults_without_configuration() {
        let theme = from_ghostty_text(&[], |_| None);
        assert_eq!(theme.background, 0x0128_2c34);
        assert!(theme.palette.is_empty());
        assert!(ghostty_theme_paths(Path::new("/h"), "../x").is_empty());
    }
}
