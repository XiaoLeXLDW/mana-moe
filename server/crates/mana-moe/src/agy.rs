//! Integration with the documented agy CLI and statusLine hook.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[cfg(windows)]
mod conpty;

pub fn resolve_agy_executable(configured: &str) -> Option<PathBuf> {
    let path = Path::new(configured);
    if path.is_file() {
        return Some(path.to_owned());
    }
    let local = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    let exe = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
    exe.is_file().then_some(exe)
}

/// Blocking. Use the caller's stop flag and last successfully ingested quota timestamp.
pub fn refresh(
    configured: &str,
    cwd: &Path,
    timeout_seconds: f64,
    observed: impl Fn() -> i64,
    stopped: impl Fn() -> bool,
) -> bool {
    #[cfg(windows)]
    {
        if stopped() || !timeout_seconds.is_finite() {
            return false;
        }
        let Some(exe) = resolve_agy_executable(configured) else {
            return false;
        };
        conpty::refresh(&exe, cwd, timeout_seconds, observed, stopped).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = (configured, cwd, timeout_seconds, observed, stopped);
        false
    }
}

pub fn settings_path() -> Result<PathBuf> {
    let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|v| !v.is_empty())
        .context("Home directory is unavailable")?;
    Ok(PathBuf::from(home)
        .join(".gemini")
        .join("antigravity-cli")
        .join("settings.json"))
}

fn quote(path: &Path) -> Result<String> {
    let absolute = std::path::absolute(path)?;
    let text = absolute.to_str().context("Path must be valid UTF-8")?;
    ensure!(
        !text.contains(['"', '%', '\r', '\n', '\0', '!', '$', '`']),
        "Unsupported character in statusLine path"
    );
    // agy.exe's buildStatusLineCmd wraps the entire command in cmd /s /c "...".
    // configureSysProcAttr passes that last argument verbatim. Leave simple paths
    // bare and protect cmd metacharacters as well as whitespace.
    if cfg!(windows)
        && !text.contains(char::is_whitespace)
        && !text.contains(['&', '|', '<', '>', '^', '(', ')'])
    {
        return Ok(text.to_owned());
    }
    // Double trailing backslashes so the closing quote remains a delimiter.
    let trailing = if cfg!(windows) {
        text.len() - text.trim_end_matches('\\').len()
    } else {
        0
    };
    Ok(format!("\"{text}{}\"", "\\".repeat(trailing)))
}

fn read_settings(settings_path: &Path) -> Result<Option<String>> {
    let raw = match fs::read_to_string(settings_path) {
        Ok(raw) => Some(raw),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    Ok(raw)
}

fn parse_settings(raw: Option<&str>) -> Result<Value> {
    let raw = raw
        .unwrap_or_default()
        .trim_start_matches('\u{feff}')
        .trim();
    let settings: Value = if raw.is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw).context("Invalid agy settings JSON")?
    };
    Ok(settings)
}

// Read one path in the syntax emitted by quote(), leaving all arguments for
// exact matching. A shell command containing our filename is not our hook.
fn path_arg(text: &str) -> Option<(&str, &str)> {
    let (path, rest) = if let Some(quoted) = text.strip_prefix('"') {
        quoted.split_once('"')?
    } else {
        let (path, rest) = text.split_at(text.find(' ').unwrap_or(text.len()));
        if path.contains(['&', '|', '<', '>', '^', '(', ')', ';'])
            || path.contains(char::is_whitespace)
        {
            return None;
        }
        (path, rest)
    };
    (!path.is_empty()
        && !path.starts_with('-')
        && !path.contains(['"', '%', '\r', '\n', '\0', '!', '$', '`']))
    .then_some((path, rest))
}

fn named(path: &str, name: &str) -> bool {
    path.rsplit(['/', '\\'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case(name))
}

fn generated_command(command: &str) -> bool {
    let command = command
        .strip_prefix('@')
        .filter(|s| s.starts_with('"'))
        .unwrap_or(command);
    let Some((exe, args)) = path_arg(command) else {
        return false;
    };
    if named(exe, "mana-moe.exe") {
        return args == " statusline"
            || args
                .strip_prefix(" statusline --data-dir ")
                .and_then(path_arg)
                .is_some_and(|(_, rest)| rest.is_empty());
    }
    if named(exe, "python.exe") {
        // The old CREATE_NO_WINDOW launcher used a fixed inline script.
        return args.strip_prefix(r#" -IS -c "import subprocess as s,sys;p=s.run([r'"#)
            .and_then(|s| s.strip_suffix(r#"','statusline'],input=sys.stdin.buffer.read(),stdout=s.PIPE,creationflags=s.CREATE_NO_WINDOW);sys.stdout.buffer.write(p.stdout);sys.exit(p.returncode)""#))
            .is_some_and(|path| !path.contains(['\'', '"', '\r', '\n']) && named(path, "mana-moe.exe"));
    }
    let bridge =
        |path: &str| named(path, "mana_statusline.cmd") || named(path, "mana_statusline.py");
    if args.is_empty() {
        return bridge(exe);
    }
    // The legacy installer also wrote unquoted absolute paths containing spaces.
    Path::new(command).is_absolute()
        && bridge(command)
        && !command.contains(['"', '&', '|', '<', '>', '^', ';', '\r', '\n'])
        && !args.contains(':')
        && command
            .match_indices(' ')
            .all(|(end, _)| Path::new(&command[..end]).extension().is_none())
}

fn stale(existing: &Value, desired: &Value) -> bool {
    if existing == desired
        || existing["type"] != "command"
        || existing["stack_with_default"] != true
        || existing.as_object().is_none_or(|fields| fields.len() != 3)
    {
        return false;
    }
    existing["command"].as_str().is_some_and(generated_command)
}

#[cfg(windows)]
pub fn stale_hook(path: &Path, dir: Option<&Path>) -> Result<bool> {
    let desired = patch(dir)?;
    Ok(stale(
        &parse_settings(read_settings(path)?.as_deref())?["statusLine"],
        &desired["statusLine"],
    ))
}

/// Returns only the patch; existing settings may include private account details.
pub fn patch(data_dir: Option<&Path>) -> Result<Value> {
    command_patch(&env::current_exe()?, data_dir)
}

fn command_patch(exe: &Path, data_dir: Option<&Path>) -> Result<Value> {
    let exe = quote(exe)?;
    // Avoid adjacent opening quotes when agy adds its outer pair.
    let prefix = if cfg!(windows) && exe.starts_with('"') {
        "@"
    } else {
        ""
    };
    let mut command = format!("{prefix}{exe} statusline");
    if let Some(dir) = data_dir {
        command.push_str(" --data-dir ");
        command.push_str(&quote(dir)?);
    }
    Ok(json!({"statusLine":{"type":"command","command":command,"stack_with_default":true}}))
}

fn backup(path: &Path, raw: &str) -> Result<PathBuf> {
    use io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut stamp = crate::now();
    loop {
        let target = path.with_added_extension(format!("mana-moe-backup-{stamp}"));
        match options.open(&target) {
            Ok(mut file) => {
                file.write_all(raw.as_bytes())?;
                file.sync_all()?;
                return Ok(target);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => stamp += 1,
            Err(e) => return Err(e.into()),
        }
    }
}

pub struct Setup {
    raw: Option<String>,
    settings: Value,
    pub previous: Option<String>,
    pub foreign: bool,
}

impl Setup {
    pub fn inspect(path: &Path, patch: &Value) -> Result<Self> {
        let raw = read_settings(path)?;
        let settings = parse_settings(raw.as_deref())?;
        let fields = settings
            .as_object()
            .context("agy settings must be a JSON object")?;
        let mut hooks = fields
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case("statusLine"));
        let hook = hooks.next();
        ensure!(hooks.next().is_none(), "Multiple agy statusLine entries");
        let previous = hook.map(|(_, value)| {
            value["command"]
                .as_str()
                .or_else(|| value.as_str())
                .unwrap_or("(no command)")
                .to_owned()
        });
        let foreign = hook.is_some_and(|(key, value)| {
            key != "statusLine"
                || (*value != patch["statusLine"] && !stale(value, &patch["statusLine"]))
        });
        Ok(Self {
            raw,
            settings,
            previous,
            foreign,
        })
    }

    pub fn apply(&mut self, path: &Path, patch: &Value, replace: bool) -> Result<Option<PathBuf>> {
        ensure!(
            !self.foreign || replace,
            "An agy statusLine already exists. Review it before using --apply --replace."
        );
        if self.settings["statusLine"] == patch["statusLine"] {
            return Ok(None);
        }
        ensure!(
            read_settings(path)? == self.raw,
            "agy settings changed during setup. Retry."
        );
        self.settings
            .as_object_mut()
            .unwrap()
            .retain(|k, _| !k.eq_ignore_ascii_case("statusLine"));
        self.settings["statusLine"] = patch["statusLine"].clone();
        if let Some(raw) = &self.raw {
            let saved = backup(path, raw)?;
            mana_core::atomic_json(path, &self.settings)
                .with_context(|| format!("Original settings backed up to {}", saved.display()))?;
            Ok(Some(saved))
        } else {
            mana_core::create_json(path, &self.settings)?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_commands_quote_only_when_needed() -> Result<()> {
        for (path, expected) in [
            (
                r"C:\Tools\mana-moe.exe",
                r"C:\Tools\mana-moe.exe statusline",
            ),
            (
                r"C:\Mana Moe\mana-moe.exe",
                r#"@"C:\Mana Moe\mana-moe.exe" statusline"#,
            ),
            (
                r"C:\A&B\mana-moe.exe",
                r#"@"C:\A&B\mana-moe.exe" statusline"#,
            ),
        ] {
            let patch = command_patch(Path::new(path), Some(Path::new(r"C:\Test Data")))?;
            assert_eq!(
                patch["statusLine"]["command"],
                format!(r#"{expected} --data-dir "C:\Test Data""#)
            );
            assert!(!stale(&patch["statusLine"], &patch["statusLine"]));
        }
        Ok(())
    }

    #[test]
    fn custom_statusline_commands_and_options_are_foreign() {
        let desired =
            json!({"type":"command","command":"mana-moe.exe statusline","stack_with_default":true});
        let mut hook = desired.clone();
        for command in [
            r"other-mana-moe.exe statusline",
            r"mana-moe.exe statusline-other",
            r"mana-moe.exe statusline --custom",
            r"mana-moe.exe statusline --data-dir C:\test && third-party.exe",
            r#"mana-moe.exe statusline --data-dir "C:\test" --custom"#,
            r#"cmd.exe /c "C:\other\mana-moe.exe statusline""#,
            r#"C:\other.exe C:\legacy\mana_statusline.cmd"#,
            r#"C:\legacy\mana_statusline.cmd | other.exe"#,
        ] {
            hook["command"] = command.into();
            assert!(!stale(&hook, &desired), "{command}");
        }
        hook["command"] = json!(r"C:\old\mana-moe.exe statusline");
        assert!(stale(&hook, &desired));
        hook["stack_with_default"] = false.into();
        assert!(!stale(&hook, &desired));
        hook["stack_with_default"] = true.into();
        hook["custom"] = true.into();
        assert!(!stale(&hook, &desired));
    }

    #[test]
    fn setup_preserves_settings_and_refuses_conflicts() -> Result<()> {
        let dir = env::temp_dir().join(format!("agy setup test {}", getrandom::u64().unwrap()));
        fs::create_dir_all(&dir)?;
        let file = dir.join("settings.json");
        let exe = dir.join("mana-moe.exe");
        let preview = command_patch(&exe, Some(&dir))?;
        let apply = |dir: Option<&Path>| -> Result<Option<PathBuf>> {
            let patch = command_patch(&exe, dir)?;
            Setup::inspect(&file, &patch)?.apply(&file, &patch, false)
        };
        assert!(!file.exists());
        assert_eq!(preview["statusLine"]["stack_with_default"], true);
        let command = preview["statusLine"]["command"].as_str().unwrap();
        assert!(command.contains(" statusline --data-dir \""));
        fs::write(&file, "\u{feff}{\"other\":{\"kept\":true}}")?;
        assert!(apply(Some(&dir))?.is_some());
        assert!(apply(Some(&dir))?.is_none());
        let saved = fs::read(&file)?;
        let parsed: Value = serde_json::from_slice(&saved)?;
        assert_eq!(parsed["other"]["kept"], true);
        assert_eq!(parsed["statusLine"], preview["statusLine"]);
        let mut old = parsed.clone();
        old["statusLine"]["command"] = json!(format!(
            "\"old/mana-moe.exe\" statusline --data-dir {}",
            quote(&dir)?
        ));
        assert!(stale(&old["statusLine"], &preview["statusLine"]));
        mana_core::atomic_json(&file, &old)?;
        apply(Some(&dir))?;
        assert_eq!(mana_core::read_json(&file)?, parsed);
        let backup = apply(None)?.unwrap();
        assert_eq!(fs::read(backup)?, saved);
        for invalid in ["[]", "{", r#"{"statusLine":{"command":"other"}}"#] {
            fs::write(&file, invalid)?;
            assert!(apply(None).is_err());
            assert_eq!(fs::read_to_string(&file)?, invalid);
        }
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
