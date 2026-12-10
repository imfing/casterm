//! Built-in and file-based Ghostty themes with browser-selected light/dark pairs.
//!
//! Palettes come from Ghostty's iTerm2-Color-Schemes collection (MIT), except
//! ghostty (its defaults) and ghostty-light (Tomorrow).

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub palette: [String; 16],
}

impl Theme {
    fn from_array(colors: &[&str; 19]) -> Self {
        Self {
            background: colors[0].to_owned(),
            foreground: colors[1].to_owned(),
            cursor: colors[2].to_owned(),
            palette: std::array::from_fn(|i| colors[i + 3].to_owned()),
        }
    }

    /// `[background, foreground, cursor, palette 0..15]`.
    pub fn to_array(&self) -> [&str; 19] {
        std::array::from_fn(|i| match i {
            0 => self.background.as_str(),
            1 => self.foreground.as_str(),
            2 => self.cursor.as_str(),
            _ => self.palette[i - 3].as_str(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeChoice {
    pub dark: Theme,
    pub light: Option<Theme>,
}

/// Built-in `[background, foreground, cursor, palette 0..15]` palettes, in `--help` order.
#[rustfmt::skip]
pub const BUILTINS: [(&str, [&str; 19]); 22] = [
    ("ghostty", [
        "#282c34", "#ffffff", "#ffffff",
        "#1d1f21", "#cc6666", "#b5bd68", "#f0c674", "#81a2be", "#b294bb", "#8abeb7", "#c5c8c6",
        "#666666", "#d54e53", "#b9ca4a", "#e7c547", "#7aa6da", "#c397d8", "#70c0b1", "#eaeaea",
    ]),
    ("ghostty-light", [
        "#ffffff", "#4d4d4c", "#4d4d4c",
        "#000000", "#c82829", "#718c00", "#eab700", "#4271ae", "#8959a8", "#3e999f", "#bfbfbf",
        "#000000", "#c82829", "#718c00", "#eab700", "#4271ae", "#8959a8", "#3e999f", "#ffffff",
    ]),
    ("catppuccin-mocha", [
        "#1e1e2e", "#cdd6f4", "#f5e0dc",
        "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#a6adc8",
        "#585b70", "#f37799", "#89d88b", "#ebd391", "#74a8fc", "#f2aede", "#6bd7ca", "#bac2de",
    ]),
    ("catppuccin-latte", [
        "#eff1f5", "#4c4f69", "#dc8a78",
        "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#acb0be",
        "#6c6f85", "#de293e", "#49af3d", "#eea02d", "#456eff", "#fe85d8", "#2d9fa8", "#bcc0cc",
    ]),
    ("dracula", [
        "#282a36", "#f8f8f2", "#f8f8f2",
        "#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2",
        "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff",
    ]),
    ("nord", [
        "#2e3440", "#d8dee9", "#eceff4",
        "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0",
        "#596377", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4",
    ]),
    ("gruvbox-dark", [
        "#282828", "#ebdbb2", "#ebdbb2",
        "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
        "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2",
    ]),
    ("gruvbox-light", [
        "#fbf1c7", "#3c3836", "#3c3836",
        "#fbf1c7", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#7c6f64",
        "#928374", "#9d0006", "#79740e", "#b57614", "#076678", "#8f3f71", "#427b58", "#3c3836",
    ]),
    // Bright black lifted off the background so dim text stays visible.
    ("solarized-dark", [
        "#002b36", "#839496", "#839496",
        "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
        "#335e69", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
    ]),
    ("solarized-light", [
        "#fdf6e3", "#657b83", "#657b83",
        "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#bbb5a2",
        "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
    ]),
    ("tokyo-night", [
        "#1a1b26", "#c0caf5", "#c0caf5",
        "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6",
        "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5",
    ]),
    ("tokyo-night-day", [
        "#e1e2e7", "#3760bf", "#3760bf",
        "#e9e9ed", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#6172b0",
        "#a1a6c5", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#3760bf",
    ]),
    ("one-dark", [
        "#21252b", "#abb2bf", "#abb2bf",
        "#21252b", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#abb2bf",
        "#767676", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#abb2bf",
    ]),
    ("one-light", [
        "#f9f9f9", "#2a2c33", "#bbbbbb",
        "#000000", "#de3e35", "#3f953a", "#d2b67c", "#2f5af3", "#950095", "#3f953a", "#bbbbbb",
        "#000000", "#de3e35", "#3f953a", "#d2b67c", "#2f5af3", "#a00095", "#3f953a", "#ffffff",
    ]),
    ("github-dark", [
        "#0d1117", "#e6edf3", "#2f81f7",
        "#484f58", "#ff7b72", "#3fb950", "#d29922", "#58a6ff", "#bc8cff", "#39c5cf", "#b1bac4",
        "#6e7681", "#ffa198", "#56d364", "#e3b341", "#79c0ff", "#d2a8ff", "#56d4dd", "#ffffff",
    ]),
    ("github-light", [
        "#ffffff", "#1f2328", "#0969da",
        "#24292f", "#cf222e", "#116329", "#4d2d00", "#0969da", "#8250df", "#1b7c83", "#6e7781",
        "#57606a", "#a40e26", "#1a7f37", "#633c01", "#218bff", "#a475f9", "#3192aa", "#8c959f",
    ]),
    ("github-dark-high-contrast", [
        "#0a0c10", "#f0f3f6", "#71b7ff",
        "#7a828e", "#ff9492", "#26cd4d", "#f0b72f", "#71b7ff", "#cb9eff", "#39c5cf", "#d9dee3",
        "#9ea7b3", "#ffb1af", "#4ae168", "#f7c843", "#91cbff", "#dbb7ff", "#56d4dd", "#ffffff",
    ]),
    ("github-light-high-contrast", [
        "#ffffff", "#0e1116", "#0349b4",
        "#0e1116", "#a0111f", "#024c1a", "#3f2200", "#0349b4", "#622cbc", "#1b7c83", "#66707b",
        "#4b535d", "#86061d", "#055d20", "#4e2c00", "#1168e3", "#844ae7", "#3192aa", "#88929d",
    ]),
    ("rose-pine", [
        "#191724", "#e0def4", "#e0def4",
        "#26233a", "#eb6f92", "#31748f", "#f6c177", "#9ccfd8", "#c4a7e7", "#ebbcba", "#e0def4",
        "#6e6a86", "#eb6f92", "#31748f", "#f6c177", "#9ccfd8", "#c4a7e7", "#ebbcba", "#e0def4",
    ]),
    ("rose-pine-dawn", [
        "#faf4ed", "#575279", "#575279",
        "#f2e9e1", "#b4637a", "#286983", "#ea9d34", "#56949f", "#907aa9", "#d7827e", "#575279",
        "#9893a5", "#b4637a", "#286983", "#ea9d34", "#56949f", "#907aa9", "#d7827e", "#575279",
    ]),
    ("kanagawa", [
        "#1f1f28", "#dcd7ba", "#dcd7ba",
        "#090618", "#c34043", "#76946a", "#c0a36e", "#7e9cd8", "#957fb8", "#6a9589", "#c8c093",
        "#727169", "#e82424", "#98bb6c", "#e6c384", "#7fb4ca", "#938aa9", "#7aa89f", "#dcd7ba",
    ]),
    ("everforest-dark", [
        "#1e2326", "#d3c6aa", "#e69875",
        "#7a8478", "#e67e80", "#a7c080", "#dbbc7f", "#7fbbb3", "#d699b6", "#83c092", "#f2efdf",
        "#a6b0a0", "#f85552", "#8da101", "#dfa000", "#3a94c5", "#df69ba", "#35a77c", "#fffbef",
    ]),
];

pub fn builtin_names() -> impl Iterator<Item = &'static str> {
    BUILTINS.iter().map(|(name, _)| *name)
}

pub fn builtin(name: &str) -> Option<Theme> {
    let key = name.trim().to_ascii_lowercase().replace([' ', '_'], "-");
    BUILTINS
        .iter()
        .find(|(n, _)| *n == key)
        .map(|(_, colors)| Theme::from_array(colors))
}

pub fn default_theme() -> Theme {
    Theme::from_array(&BUILTINS[0].1)
}

impl ThemeChoice {
    pub fn resolve(spec: &str) -> Result<Self> {
        let spec = spec.trim();
        if spec.eq_ignore_ascii_case("auto") {
            return Ok(Self {
                dark: default_theme(),
                light: builtin("ghostty-light"),
            });
        }
        if spec.starts_with("light:") || spec.starts_with("dark:") {
            let (mut light, mut dark) = (None, None);
            for part in spec.split(',') {
                let part = part.trim();
                if let Some(name) = part.strip_prefix("light:") {
                    light = Some(resolve_one(name)?);
                } else if let Some(name) = part.strip_prefix("dark:") {
                    dark = Some(resolve_one(name)?);
                } else {
                    bail!("--theme {spec:?}: expected light:NAME,dark:NAME");
                }
            }
            return match (light, dark) {
                (Some(light), Some(dark)) => Ok(Self {
                    dark,
                    light: Some(light),
                }),
                _ => bail!("--theme {spec:?}: give both light:NAME and dark:NAME"),
            };
        }
        Ok(Self {
            dark: resolve_one(spec)?,
            light: None,
        })
    }
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            dark: default_theme(),
            light: builtin("ghostty-light"),
        }
    }
}

fn resolve_one(name: &str) -> Result<Theme> {
    let name = name.trim();
    if let Some(t) = builtin(name) {
        return Ok(t);
    }
    let path = expand_home(name);
    if path.is_file() {
        return load_file(&path);
    }
    let looks_like_path = name.contains(['/', '\\']) || name.starts_with('.');
    if !looks_like_path {
        for dir in ghostty_theme_dirs() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return load_file(&candidate);
            }
        }
    }
    bail!(
        "unknown theme {name:?}: use auto, {}, a Ghostty theme file, or the name of a theme \
         installed with Ghostty",
        builtin_names().collect::<Vec<_>>().join(", ")
    )
}

fn load_file(path: &Path) -> Result<Theme> {
    let src = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read theme file {}", path.display()))?;
    parse_ghostty_theme(&src).with_context(|| format!("theme file {}", path.display()))
}

fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(p),
    }
}

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn ghostty_theme_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(res) = std::env::var_os("GHOSTTY_RESOURCES_DIR") {
        dirs.push(PathBuf::from(res).join("themes"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(xdg).join("ghostty/themes"));
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join(".config/ghostty/themes"));
    }
    if cfg!(target_os = "macos") {
        dirs.push("/Applications/Ghostty.app/Contents/Resources/ghostty/themes".into());
    } else if cfg!(unix) {
        dirs.push("/usr/share/ghostty/themes".into());
        dirs.push("/usr/local/share/ghostty/themes".into());
    }
    dirs
}

pub fn parse_ghostty_theme(src: &str) -> Result<Theme> {
    let mut palette: [Option<String>; 16] = Default::default();
    let mut fg = None;
    let mut bg = None;
    let mut cursor = None;

    for (i, raw) in src.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lineno = i + 1;
        let (key, value) = match line.split_once('=') {
            Some((key, value)) => (key.trim(), unquote(value.trim())),
            // A bare key is a boolean set to true; none of ours is boolean.
            None if line.contains(char::is_whitespace) => {
                bail!("line {lineno}: expected `key = value`, got {line:?}");
            }
            None => (line, "true"),
        };
        let slot = match key {
            "palette" => {
                let Some((index, color)) = value.split_once('=') else {
                    bail!("line {lineno}: expected `palette = N=#rrggbb`, got {line:?}");
                };
                let index: u8 = index
                    .trim()
                    .parse()
                    .with_context(|| format!("line {lineno}: bad palette index"))?;
                let color = parse_color(color.trim())
                    .with_context(|| format!("line {lineno}: palette {index}"))?;
                if let Some(entry) = palette.get_mut(usize::from(index)) {
                    *entry = Some(color);
                }
                continue;
            }
            "foreground" => &mut fg,
            "background" => &mut bg,
            "cursor-color" => &mut cursor,
            _ => continue,
        };
        *slot = Some(parse_color(value).with_context(|| format!("line {lineno}: {key}"))?);
    }

    let defaults = &BUILTINS[0].1;
    let foreground = fg.unwrap_or_else(|| defaults[1].to_owned());
    let background = bg.unwrap_or_else(|| defaults[0].to_owned());
    Ok(Theme {
        cursor: cursor.unwrap_or_else(|| foreground.clone()),
        foreground,
        background,
        palette: std::array::from_fn(|i| {
            palette[i]
                .take()
                .unwrap_or_else(|| defaults[i + 3].to_owned())
        }),
    })
}

fn unquote(v: &str) -> &str {
    v.strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(v)
}

fn parse_color(v: &str) -> Result<String> {
    let hex = v.strip_prefix('#').unwrap_or(v);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("invalid color {v:?} (expected #rrggbb; X11 color names are not supported)");
    }
    let hex = hex.to_ascii_lowercase();
    match hex.len() {
        6 => Ok(format!("#{hex}")),
        3 => Ok(hex.chars().fold(String::from("#"), |mut s, c| {
            s.push(c);
            s.push(c);
            s
        })),
        _ => bail!("invalid color {v:?} (expected #rrggbb)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNIPPET: &str = r##"
# Rose Pine (from Ghostty's themes/ directory)
palette = 0=#26233a
palette = 1=#eb6f92
palette = 2=#31748f
palette = 3=#f6c177
palette = 4=#9ccfd8
palette = 5=#c4a7e7
palette = 6=#ebbcba
palette = 7=#e0def4
palette = 8=#6e6a86
palette=9=EB6F92
palette = 10 = #31748f
palette = 11=#f6c177
palette = 12=#9ccfd8
palette = 13=#c4a7e7
palette = 14=#ebbcba
palette = 15=#e0def4
palette = 200=#123456
background = 191724
foreground = "#e0def4"
cursor-color = #e0def4
cursor-text = #191724
selection-background = #403d52
selection-foreground = #e0def4
fullscreen
background-opacity = 0.9
window-decoration
"##;

    #[test]
    fn parses_a_ghostty_theme_file() {
        let t = parse_ghostty_theme(SNIPPET).unwrap();
        assert_eq!(t.palette[0], "#26233a");
        assert_eq!(t.palette[9], "#eb6f92");
        assert_eq!(t.palette[10], "#31748f");
        assert_eq!(t.palette[15], "#e0def4");
        assert_eq!(t.background, "#191724");
        assert_eq!(t.foreground, "#e0def4");
        assert_eq!(t.cursor, "#e0def4");
    }

    #[test]
    fn missing_entries_fall_back_like_ghostty() {
        let t =
            parse_ghostty_theme("background = #000000\nforeground = #eeeeee\npalette = 1=#f00\n")
                .unwrap();
        assert_eq!(t.palette[1], "#ff0000");
        assert_eq!(t.palette[2], default_theme().palette[2]);
        assert_eq!(t.cursor, "#eeeeee");
        assert_eq!(parse_ghostty_theme("").unwrap(), default_theme());
    }

    #[test]
    fn rejects_bad_values_with_line_numbers() {
        for (src, needle) in [
            ("background = #12345", "line 1"),
            ("\nforeground = red", "line 2"),
            ("palette = x=#ffffff", "palette index"),
            ("palette = 1", "palette = N="),
            ("just words", "key = value"),
            ("background", "line 1: background"),
        ] {
            let err = format!("{:#}", parse_ghostty_theme(src).unwrap_err());
            assert!(err.contains(needle), "{src:?}: {err}");
        }
    }

    #[test]
    fn builtins() {
        assert_eq!(builtin_names().count(), 22);
        for name in builtin_names() {
            let t = builtin(name).unwrap_or_else(|| panic!("{name}"));
            for c in t.to_array() {
                assert!(
                    c.len() == 7
                        && c.starts_with('#')
                        && c[1..].bytes().all(|b| b.is_ascii_hexdigit()),
                    "{name}: bad color {c}"
                );
            }
        }
        assert_eq!(builtin("ghostty").unwrap().background, "#282c34");
        assert_eq!(builtin("ghostty-light").unwrap().background, "#ffffff");
        assert_eq!(builtin("catppuccin-mocha").unwrap().background, "#1e1e2e");
        assert_eq!(builtin("catppuccin-latte").unwrap().foreground, "#4c4f69");
        assert_eq!(builtin("dracula").unwrap().palette[5], "#ff79c6");
        assert_eq!(builtin("nord").unwrap().background, "#2e3440");
        assert_eq!(builtin("gruvbox-dark").unwrap().palette[11], "#fabd2f");
        assert_eq!(builtin("solarized-dark").unwrap().background, "#002b36");
        assert_eq!(builtin("tokyo-night").unwrap().palette[4], "#7aa2f7");
        assert_eq!(builtin("one-dark").unwrap().background, "#21252b");
        assert_eq!(builtin("github-dark").unwrap().background, "#0d1117");
        assert_eq!(
            builtin("github-light-high-contrast").unwrap().foreground,
            "#0e1116"
        );
        assert_eq!(builtin("rose-pine-dawn").unwrap().background, "#faf4ed");
        assert_eq!(builtin("kanagawa").unwrap().background, "#1f1f28");
        assert_eq!(builtin("Catppuccin Mocha"), builtin("catppuccin-mocha"));
        assert_eq!(builtin("TOKYO_NIGHT"), builtin("tokyo-night"));
        assert!(builtin("nope").is_none());
        assert_eq!(default_theme(), builtin("ghostty").unwrap());
    }

    #[test]
    fn resolve_specs() {
        let auto = ThemeChoice::resolve("auto").unwrap();
        assert_eq!(auto.dark, default_theme());
        assert_eq!(auto.light, builtin("ghostty-light"));
        let fixed = ThemeChoice::resolve("dracula").unwrap();
        assert_eq!(fixed.dark, builtin("dracula").unwrap());
        assert!(fixed.light.is_none());
        let pair = ThemeChoice::resolve("light:catppuccin-latte,dark:catppuccin-mocha").unwrap();
        assert_eq!(pair.dark, builtin("catppuccin-mocha").unwrap());
        assert_eq!(pair.light, builtin("catppuccin-latte"));
        assert!(ThemeChoice::resolve("light:catppuccin-latte").is_err());
        assert!(ThemeChoice::resolve("light:no-such-theme,dark:nord").is_err());
        let err = ThemeChoice::resolve("no-such-theme")
            .unwrap_err()
            .to_string();
        assert!(err.contains("tokyo-night"), "{err}");
    }

    #[test]
    fn resolve_theme_file() {
        let dir = std::env::temp_dir().join(format!("casterm-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rose-pine");
        std::fs::write(&path, SNIPPET).unwrap();
        let t = ThemeChoice::resolve(path.to_str().unwrap()).unwrap();
        assert_eq!(t.dark.background, "#191724");
        std::fs::write(&path, "background = nope\n").unwrap();
        let err = format!(
            "{:#}",
            ThemeChoice::resolve(path.to_str().unwrap()).unwrap_err()
        );
        assert!(err.contains("rose-pine") && err.contains("line 1"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn installed_ghostty_themes_parse() {
        for dir in ghostty_theme_dirs() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    load_file(&path).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
                }
            }
        }
    }
}
