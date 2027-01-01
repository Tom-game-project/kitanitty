use crate::cell::*;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub fg: (u8, u8, u8),
    pub bg: (u8, u8, u8),
    pub cursor: (u8, u8, u8),
    pub selection: (u8, u8, u8),
    pub ansi: [(u8, u8, u8); 16],
}

impl Palette {
    pub const DEFAULT: Self = Self {
        fg: (220, 220, 220),
        bg: (16, 18, 23),
        cursor: (180, 195, 235),
        selection: (83, 151, 235),
        ansi: [
            (0, 0, 0),
            (205, 49, 49),
            (13, 188, 121),
            (229, 229, 16),
            (36, 114, 200),
            (188, 63, 188),
            (17, 168, 205),
            (229, 229, 229),
            (102, 102, 102),
            (241, 76, 76),
            (35, 209, 139),
            (245, 245, 67),
            (59, 142, 234),
            (214, 112, 214),
            (41, 184, 219),
            (255, 255, 255),
        ],
    };

    #[inline]
    pub fn resolve(&self, color: Color, foreground: bool) -> (u8, u8, u8) {
        match color.kind() {
            ColorKind::Default => {
                if foreground {
                    self.fg
                } else {
                    self.bg
                }
            }
            ColorKind::Rgb(r, g, b) => (r, g, b),
            ColorKind::Indexed(n) => {
                if n < 16 {
                    self.ansi[n as usize]
                } else if n < 232 {
                    let k = n - 16;
                    let v = |c: u8| if c == 0 { 0 } else { 55 + 40 * c };
                    (v(k / 36), v(k / 6 % 6), v(k % 6))
                } else {
                    let v = 8 + 10 * (n - 232);
                    (v, v, v)
                }
            }
        }
    }

    #[inline]
    pub fn style_colors(&self, style: Style) -> ((u8, u8, u8), (u8, u8, u8)) {
        let mut fg = self.resolve(style.fg, true);
        let mut bg = self.resolve(style.bg, false);
        if style.has(INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if style.has(DIM) {
            fg = (fg.0 / 2, fg.1 / 2, fg.2 / 2);
        }
        if style.has(HIDDEN) {
            fg = bg;
        }
        (fg, bg)
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Osc52Mode {
    Off,
    #[default]
    Write,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub font: Option<String>,
    pub font_fallbacks: Vec<String>,
    pub font_size: u32,
    pub width: i32,
    pub height: i32,
    pub padding: i32,
    pub scrollback: usize,
    pub shell: Option<String>,
    pub term: String,
    pub osc52: Osc52Mode,
    pub vsync: bool,
    pub palette: Palette,
    pub command: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font: None,
            font_fallbacks: Vec::new(),
            font_size: 16,
            width: 960,
            height: 600,
            padding: 0,
            scrollback: 5000,
            shell: None,
            term: "xterm-256color".into(),
            osc52: Osc52Mode::Write,
            vsync: false,
            palette: Palette::DEFAULT,
            command: Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliAction {
    Run(Box<Config>),
    Help,
    ListFonts,
    Version,
}

pub const USAGE: &str = "\
Usage: kitanitty [OPTIONS] [-e COMMAND [ARGS...]] [-- COMMAND [ARGS...]]

Options:
  --config <PATH>     Load configuration from PATH
  --font <NAME>       Use an installed font family or a font file
  --font-size <SIZE>  Set the font size in pixels (6 to 96)
  --list-fonts        List the installed monospace font families
  -e <COMMAND>        Execute COMMAND instead of the default shell
  -h, --help          Show this help message
  -V, --version       Show version information";

pub fn default_config_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("KITANITTY_CONFIG").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("kitanitty").join("config"));
    }
    env::var_os("HOME").filter(|v| !v.is_empty()).map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("kitanitty")
            .join("config")
    })
}

pub fn load_from_env_and_args() -> Result<CliAction, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    load_from_slice(
        &args,
        default_config_path(),
        env::var("KITANITTY_FONT").ok(),
    )
}

fn load_from_slice(
    args: &[String],
    default_path: Option<PathBuf>,
    env_font: Option<String>,
) -> Result<CliAction, String> {
    let mut explicit_config: Option<PathBuf> = None;
    let (mut font, mut font_size) = (None, None);
    let mut command = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--config" => {
                let Some(path) = args.get(i + 1) else {
                    return Err("--config requires a path".into());
                };
                explicit_config = Some(PathBuf::from(path));
                i += 2;
            }
            arg if arg.starts_with("--config=") => {
                let path = &arg["--config=".len()..];
                if path.is_empty() {
                    return Err("--config requires a path".into());
                }
                explicit_config = Some(PathBuf::from(path));
                i += 1;
            }
            "--list-fonts" => return Ok(CliAction::ListFonts),
            arg if ["--font", "--font-size"].contains(&arg.split('=').next().unwrap()) => {
                let (key, value) = match arg.split_once('=') {
                    Some((key, value)) => (key, Some(value)),
                    None => {
                        i += 1;
                        (arg, args.get(i).map(String::as_str))
                    }
                };
                let value = value.filter(|v| !v.is_empty());
                let value = value.ok_or_else(|| format!("{key} requires a value"))?;
                if key == "--font" {
                    font = Some(value.to_string());
                } else {
                    let size = parse_font_size(value);
                    font_size = Some(size.ok_or_else(|| format!("invalid font size: {value}"))?);
                }
                i += 1;
            }
            "-e" | "--" => {
                command.extend(args[i + 1..].iter().cloned());
                if command.is_empty() {
                    return Err(format!("{} requires a command", args[i]));
                }
                break;
            }
            other => return Err(format!("unknown option: {other}\n{USAGE}")),
        }
    }

    let mut config = Config::default();
    if let Some(path) = explicit_config {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read config {}: {e}", path.display()))?;
        for warn in config.parse_str(&text, Some(&path)) {
            eprintln!("{warn}");
        }
    } else if let Some(path) = default_path
        && path.is_file()
    {
        match fs::read_to_string(&path) {
            Ok(text) => {
                for warn in config.parse_str(&text, Some(&path)) {
                    eprintln!("{warn}");
                }
            }
            Err(e) => eprintln!("kitanitty: cannot read config {}: {e}", path.display()),
        }
    }

    if let Some(font) = font.or(env_font.filter(|v| !v.is_empty())) {
        config.font = Some(font);
    }
    config.font_size = font_size.unwrap_or(config.font_size);
    config.command = command;
    Ok(CliAction::Run(Box::new(config)))
}

impl Config {
    /// Parse Ghostty-style `key = value` lines. Returns non-fatal warnings.
    pub fn parse_str(&mut self, text: &str, source: Option<&Path>) -> Vec<String> {
        let mut warnings = Vec::new();
        let label = source
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "config".into());

        for (idx, raw_line) in text.lines().enumerate() {
            let line_no = idx + 1;
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                warnings.push(format!("{label}:{line_no}: expected 'key = value'"));
                continue;
            };
            let key = raw_key.trim().to_ascii_lowercase().replace('_', "-");
            let val = unquote(raw_val.trim());

            let ok = match key.as_str() {
                "font" | "font-family" => {
                    self.font = (!val.is_empty()).then(|| val.into());
                    true
                }
                "font-fallback" => {
                    if val.is_empty() {
                        self.font_fallbacks.clear();
                    } else {
                        self.font_fallbacks.push(val.into());
                    }
                    true
                }
                "font-size" => match parse_font_size(val) {
                    Some(v) => {
                        self.font_size = v;
                        true
                    }
                    None => false,
                },
                "width" | "window-width" => match val.parse::<i32>() {
                    Ok(v) if (160..=7680).contains(&v) => {
                        self.width = v;
                        true
                    }
                    _ => false,
                },
                "height" | "window-height" => match val.parse::<i32>() {
                    Ok(v) if (100..=4320).contains(&v) => {
                        self.height = v;
                        true
                    }
                    _ => false,
                },
                "padding" | "window-padding" => match val.parse::<i32>() {
                    Ok(v) if (0..=64).contains(&v) => {
                        self.padding = v;
                        true
                    }
                    _ => false,
                },
                "scrollback" | "scrollback-limit" => match val.parse::<usize>() {
                    Ok(v) if v <= 100_000 => {
                        self.scrollback = v;
                        true
                    }
                    _ => false,
                },
                "shell" => {
                    self.shell = (!val.is_empty()).then(|| val.into());
                    true
                }
                "term" => {
                    if val.is_empty() {
                        false
                    } else {
                        self.term = val.into();
                        true
                    }
                }
                "osc52" => match val.to_ascii_lowercase().as_str() {
                    "write" | "on" | "true" => {
                        self.osc52 = Osc52Mode::Write;
                        true
                    }
                    "off" | "false" | "disable" => {
                        self.osc52 = Osc52Mode::Off;
                        true
                    }
                    _ => false,
                },
                "vsync" => match parse_bool(val) {
                    Some(v) => {
                        self.vsync = v;
                        true
                    }
                    None => false,
                },
                "background" => match parse_hex_color(val) {
                    Some(c) => {
                        self.palette.bg = c;
                        true
                    }
                    None => false,
                },
                "foreground" => match parse_hex_color(val) {
                    Some(c) => {
                        self.palette.fg = c;
                        true
                    }
                    None => false,
                },
                "cursor" | "cursor-color" => match parse_hex_color(val) {
                    Some(c) => {
                        self.palette.cursor = c;
                        true
                    }
                    None => false,
                },
                "selection" | "selection-background" => match parse_hex_color(val) {
                    Some(c) => {
                        self.palette.selection = c;
                        true
                    }
                    None => false,
                },
                "palette" => match val.split_once('=') {
                    Some((idx_str, hex_str)) => match (
                        idx_str.trim().parse::<usize>(),
                        parse_hex_color(hex_str.trim()),
                    ) {
                        (Ok(n), Some(c)) if n < 16 => {
                            self.palette.ansi[n] = c;
                            true
                        }
                        _ => false,
                    },
                    None => false,
                },
                k if k.starts_with("palette") || k.starts_with("color") => {
                    let suffix = k
                        .strip_prefix("palette")
                        .or_else(|| k.strip_prefix("color"))
                        .unwrap_or("");
                    match (suffix.parse::<usize>(), parse_hex_color(val)) {
                        (Ok(n), Some(c)) if n < 16 => {
                            self.palette.ansi[n] = c;
                            true
                        }
                        _ => false,
                    }
                }
                _ => {
                    warnings.push(format!("{label}:{line_no}: unknown key '{key}'"));
                    continue;
                }
            };
            if !ok {
                warnings.push(format!(
                    "{label}:{line_no}: invalid value for '{key}': '{val}'"
                ));
            }
        }
        warnings
    }
}

fn unquote(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn parse_font_size(s: &str) -> Option<u32> {
    s.parse().ok().filter(|v| (6..=96).contains(v))
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse_hex_color(s: &str) -> Option<(u8, u8, u8)> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ghostty_style_config() {
        let mut cfg = Config::default();
        let text = "\
# Comment line
font = \"/usr/share/fonts/test.ttf\"
font-fallback = /usr/share/fonts/jp.ttf
font_fallback = /usr/share/fonts/sym.ttf
font-size = 18
window-width = 1280
window_height = 720
padding = 8
scrollback = 10000
shell = /bin/zsh
term = xterm-256color
osc52 = off
vsync = true
background = #112233
foreground = #ddeeff
cursor-color = #aabbcc
selection-background = #334455
palette = 0=#010203
palette1 = #ff0011
color15 = #fefefe
";
        let warns = cfg.parse_str(text, None);
        assert!(warns.is_empty(), "unexpected warnings: {warns:?}");
        assert_eq!(cfg.font.as_deref(), Some("/usr/share/fonts/test.ttf"));
        assert_eq!(
            cfg.font_fallbacks,
            vec!["/usr/share/fonts/jp.ttf", "/usr/share/fonts/sym.ttf"]
        );
        assert_eq!(cfg.font_size, 18);
        assert_eq!((cfg.width, cfg.height, cfg.padding), (1280, 720, 8));
        assert_eq!(cfg.scrollback, 10000);
        assert_eq!(cfg.shell.as_deref(), Some("/bin/zsh"));
        assert_eq!(cfg.osc52, Osc52Mode::Off);
        assert!(cfg.vsync);
        assert_eq!(cfg.palette.bg, (0x11, 0x22, 0x33));
        assert_eq!(cfg.palette.fg, (0xdd, 0xee, 0xff));
        assert_eq!(cfg.palette.cursor, (0xaa, 0xbb, 0xcc));
        assert_eq!(cfg.palette.selection, (0x33, 0x44, 0x55));
        assert_eq!(cfg.palette.ansi[0], (1, 2, 3));
        assert_eq!(cfg.palette.ansi[1], (0xff, 0, 0x11));
        assert_eq!(cfg.palette.ansi[15], (0xfe, 0xfe, 0xfe));
    }

    #[test]
    fn invalid_lines_warn_without_failing() {
        let mut cfg = Config::default();
        let warns = cfg.parse_str(
            "badline\nunknown-key = 1\nfont-size = 999\nbackground = #zzz\npalette = 16=#ffffff\n",
            None,
        );
        assert_eq!(warns.len(), 5);
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn cli_args_and_precedence() {
        let tmp = env::temp_dir().join(format!("kitanitty-cfg-test-{}.conf", std::process::id()));
        fs::write(&tmp, "font = /from/file.ttf\nfont-size = 20\n").unwrap();
        let args = vec![
            "--config".into(),
            tmp.display().to_string(),
            "-e".into(),
            "vim".into(),
            "foo.rs".into(),
        ];
        let res = load_from_slice(&args, None, Some("/from/env.ttf".into())).unwrap();
        let _ = fs::remove_file(&tmp);
        let CliAction::Run(cfg) = res else {
            panic!("expected Run");
        };
        assert_eq!(cfg.font.as_deref(), Some("/from/env.ttf"));
        assert_eq!(cfg.font_size, 20);
        assert_eq!(cfg.command, vec!["vim", "foo.rs"]);

        assert_eq!(
            load_from_slice(&["--help".into()], None, None).unwrap(),
            CliAction::Help
        );
        assert_eq!(
            load_from_slice(&["-V".into()], None, None).unwrap(),
            CliAction::Version
        );
        assert!(load_from_slice(&["--bogus".into()], None, None).is_err());

        let load = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            load_from_slice(&args, None, Some("Env Mono".into()))
        };
        for args in [
            &["--font", "Some Mono", "--font-size", "20", "-e", "sh"][..],
            &["--font=Some Mono", "--font-size=20", "--", "sh"],
        ] {
            let CliAction::Run(cfg) = load(args).unwrap() else {
                panic!("expected Run");
            };
            assert_eq!(cfg.font.as_deref(), Some("Some Mono"));
            assert_eq!((cfg.font_size, cfg.command), (20, vec!["sh".to_string()]));
        }
        assert_eq!(load(&["--list-fonts"]).unwrap(), CliAction::ListFonts);
        for bad in [
            &["--font"][..],
            &["--font="],
            &["--font-size", "5"],
            &["--font-size=x"],
            &["--fontx", "a"],
        ] {
            assert!(load(bad).is_err(), "{bad:?}");
        }
    }
}
