//! Starting an application from its `.desktop` file.

use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::Context;
use ini::{Ini, ParseOption};

use crate::icon_helper::IconHelper;

/// Launches the app whose windows report `app_id`.
pub fn launch_app(app_id: &str) -> anyhow::Result<()> {
    let entry =
        IconHelper::desktop_entry_for_app_id(app_id).with_context(|| format!("No installed app matches {app_id}"))?;
    launch_desktop_file(entry.path())
}

/// Tells the user that `app_id` could not be started, with a desktop
/// notification when `notify-send` is installed, and in the log.
pub fn report_failure(app_id: &str, err: &anyhow::Error) {
    tracing::warn!("Could not launch {app_id}: {err:#}");
    let name = IconHelper::app_name(app_id);
    let mut notify = Command::new("notify-send");
    notify
        .args(["--app-name=Faro", "--icon=dialog-error"])
        .arg(format!("Could not start {name}"))
        .arg(notification_body(err));
    let _ = spawn_detached(&mut notify);
}

/// The error's causes as sentences, escaped for notification servers that
/// read the body as markup.
fn notification_body(err: &anyhow::Error) -> String {
    let text: Vec<String> = err.chain().map(|cause| format!("{cause}.")).collect();
    text.join(" ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Terminals that can run a command, most preferred first, each with the
/// argument that comes before the command (empty when none is needed).
const TERMINALS: [(&str, &str); 8] = [
    ("cosmic-term", "-e"),
    ("x-terminal-emulator", "-e"),
    ("alacritty", "-e"),
    ("foot", ""),
    ("kitty", ""),
    ("konsole", "-e"),
    ("gnome-terminal", "--"),
    ("xterm", "-e"),
];

/// The terminal to run a `Terminal=true` app in, as a program and the
/// arguments before the app's command: `$TERMINAL` when set (it may carry
/// its own arguments), else the first installed one from `TERMINALS`. A
/// terminal listed in `TERMINALS` gets its own flag; any other gets `-e`.
fn terminal_prefix(terminal_env: Option<&str>, installed: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let flag_for = |program: &str| {
        let name = Path::new(program)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(program);
        TERMINALS
            .iter()
            .find(|(known, _)| *known == name)
            .map_or("-e", |(_, flag)| *flag)
    };
    let mut words = match terminal_env.map(split_words).filter(|words| !words.is_empty()) {
        Some(words) => words,
        None => vec![TERMINALS.iter().find(|(program, _)| installed(program))?.0.to_owned()],
    };
    let flag = flag_for(&words[0]);
    if !flag.is_empty() {
        words.push(flag.to_owned());
    }
    Some(words)
}

fn on_path(program: &str) -> bool {
    find_program(program, None, std::env::var_os("PATH").as_deref(), Path::is_file).is_some()
}

/// Starts `command` detached from Faro: its own process group, no standard
/// streams, and `/` as the working directory unless the command has one.
/// The program is not Faro's child, so it never lingers as Faro's zombie.
///
/// A launcher's activation token in Faro's own environment is spent once
/// Faro has used it, so the child gets one only when `command` sets it.
pub fn spawn_detached(command: &mut Command) -> std::io::Result<()> {
    if command.get_current_dir().is_none() {
        command.current_dir("/");
    }
    for var in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        if !command.get_envs().any(|(key, _)| key == var) {
            command.env_remove(var);
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    // SAFETY: only plain system calls run between fork and exec, all
    // async-signal-safe.
    unsafe {
        command.pre_exec(|| match libc::fork() {
            -1 => Err(std::io::Error::last_os_error()),
            // The grandchild goes on to exec the program, at an ordinary priority.
            0 => {
                crate::sched::drop_favor();
                Ok(())
            }
            _ => libc::_exit(0),
        });
    }
    // The child exits as soon as it has forked, so the program is adopted by
    // the session's reaper, which also covers programs still running when the
    // daemon re-executes itself.
    command.spawn()?.wait()?;
    Ok(())
}

/// Starts the program a desktop file's `Exec` names, detached from Faro,
/// with the working directory from `Path`.
pub fn launch_desktop_file(path: &Path) -> anyhow::Result<()> {
    let launch = LaunchCommand::from_file(path)?;
    let mut command = Command::new(&launch.program);
    command.args(&launch.args);
    if let Some(dir) = &launch.working_dir {
        command.current_dir(dir);
    }
    spawn_detached(&mut command).with_context(|| format!("Could not run {}", launch.program))
}

#[derive(Debug, PartialEq)]
struct LaunchCommand {
    program: String,
    args: Vec<String>,
    working_dir: Option<PathBuf>,
}

impl LaunchCommand {
    fn from_file(path: &Path) -> anyhow::Result<Self> {
        // Exec values carry their own quoting and backslash rules, so the file
        // is read raw and parse_exec applies them.
        let ini = Ini::load_from_file_opt(
            path,
            ParseOption {
                enabled_escape: false,
                enabled_quote: false,
                ..Default::default()
            },
        )
        .with_context(|| format!("Could not read {}", path.display()))?;
        let section = ini
            .section(Some("Desktop Entry"))
            .context("Its .desktop file has no [Desktop Entry] section")?;
        let in_terminal = section.get("Terminal").is_some_and(|v| v.trim() == "true");
        let exec = section.get("Exec").context("Its .desktop file has no Exec line")?;
        let mut words = parse_exec(exec);
        if in_terminal {
            let terminal = std::env::var("TERMINAL").ok();
            let prefix =
                terminal_prefix(terminal.as_deref(), on_path).context("It needs a terminal, and none was found")?;
            words.splice(0..0, prefix);
        }
        let mut words = words.into_iter();
        let program = words.next().context("Its .desktop file has an empty Exec line")?;
        Ok(Self {
            program,
            args: words.collect(),
            working_dir: section
                .get("Path")
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
                .filter(|dir| dir.is_dir()),
        })
    }
}

/// File name of the settings window's program.
pub const SETTINGS_PROGRAM: &str = "faro-settings";
/// The settings window's app id: its desktop entry name and Wayland app id.
pub const SETTINGS_APP_ID: &str = "io.github.prestonbrown.Faro";

/// Where `program` is: next to `current_exe` first, so a build tree or an
/// unpacked tarball works without an install, else the first directory on
/// `path_var` that has it.
pub fn find_program(
    program: &str,
    current_exe: Option<&Path>,
    path_var: Option<&std::ffi::OsStr>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let beside = current_exe.and_then(Path::parent).map(|dir| dir.join(program));
    let on_path = path_var
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(program));
    beside.into_iter().chain(on_path).find(|p| is_file(p))
}

/// Starts the settings window; see `spawn_program`.
pub fn spawn_settings(activation_token: Option<&str>) -> anyhow::Result<()> {
    let path = find_installed(SETTINGS_PROGRAM)?;
    spawn_with_env(&path, &[], activation_token)
}

/// Starts one of Faro's programs (found as `find_program` does) with `args`,
/// in its own process group with no standard streams, so it outlives the caller.
pub fn spawn_program(program: &str, args: &[&str]) -> anyhow::Result<()> {
    spawn_with_env(&find_installed(program)?, args, None)
}

/// Starts `path` detached. `activation_token` becomes `XDG_ACTIVATION_TOKEN`,
/// which lets the new window (or an already open one) take focus.
fn spawn_with_env(path: &Path, args: &[&str], activation_token: Option<&str>) -> anyhow::Result<()> {
    let mut command = Command::new(path);
    command.args(args);
    if let Some(token) = activation_token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    spawn_detached(&mut command).with_context(|| format!("Could not run {}", path.display()))
}

/// How long a short-lived command such as `faro show` may take.
const RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs one of Faro's programs to completion and reports a failure with
/// what it printed to stderr. For short-lived commands such as `faro show`.
pub fn run_program(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let path = find_installed(program)?;
    run_to_completion(Command::new(&path).args(args), RUN_TIMEOUT)
        .with_context(|| format!("{} {} failed", program, args.join(" ")))
}

/// One of Faro's programs: next to the running program, else on `PATH`.
pub fn find_installed(program: &str) -> anyhow::Result<PathBuf> {
    find_program(
        program,
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("PATH").as_deref(),
        Path::is_file,
    )
    .with_context(|| format!("{program} is not installed (looked next to this program and on PATH)"))
}

/// Waits up to `timeout` for `command`. A non-zero exit becomes an error
/// carrying its stderr, or its exit code when it printed nothing; a command
/// still running at the deadline is killed.
fn run_to_completion(command: &mut Command, timeout: std::time::Duration) -> anyhow::Result<()> {
    use std::io::Read;
    let mut child = command
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stderr = child.stderr.take().context("no stderr pipe")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("timed out after {} s", timeout.as_secs_f32().ceil());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    if status.success() {
        return Ok(());
    }
    let text = reader.join().unwrap_or_default();
    let text = text.trim();
    if !text.is_empty() {
        anyhow::bail!("{text}")
    }
    match status.code() {
        Some(code) => anyhow::bail!("exit code {code}"),
        None => anyhow::bail!("stopped by a signal"),
    }
}

/// Splits an `Exec` value into program and arguments. Undoes the key-file
/// escapes (`\s`, `\\`, ...), then double-quote and backslash quoting, drops
/// the field codes (`%f %F %u %U %i %c %k` and the deprecated ones) and turns
/// `%%` into `%`. An argument that was only a field code disappears.
pub fn parse_exec(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    for word in split_words(&unescape_value(exec)) {
        let (expanded, had_code) = expand_field_codes(&word);
        if had_code && expanded.is_empty() {
            continue;
        }
        words.push(expanded);
    }
    words
}

/// The key-file string escapes: `\s` space, `\n`, `\t`, `\r`, `\\`.
fn unescape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Splits on unquoted whitespace. Inside double quotes a backslash escapes
/// `"`, `` ` ``, `$` and `\`; outside quotes it escapes any character.
/// Single quotes keep everything up to the next single quote as it is: the
/// spec allows only double quotes, but GLib accepts both and entries use both.
/// Percent signs are kept as they are, for `expand_field_codes`.
fn split_words(text: &str) -> Vec<String> {
    #[derive(PartialEq)]
    enum Quote {
        None,
        Double,
        Single,
    }
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote = Quote::None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (&quote, c) {
            (Quote::Single, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::Single, c) => current.push(c),
            (Quote::None, '\'') => {
                quote = Quote::Single;
                started = true;
            }
            (Quote::None, '"') => {
                quote = Quote::Double;
                started = true;
            }
            (Quote::Double, '\\') => match chars.next() {
                Some(e @ ('"' | '`' | '$' | '\\')) => current.push(e),
                Some(other) => {
                    current.push('\\');
                    current.push(other);
                }
                None => current.push('\\'),
            },
            (Quote::None, '\\') => {
                if let Some(e) = chars.next() {
                    current.push(e);
                }
                started = true;
            }
            (Quote::None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (_, c) => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    words
}

/// Removes field codes from one argument. Returns the text and whether any
/// code was seen.
fn expand_field_codes(word: &str) -> (String, bool) {
    let mut out = String::with_capacity(word.len());
    let mut had_code = false;
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some(_) => had_code = true,
            None => out.push('%'),
        }
    }
    (out, had_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(exec: &str) -> Vec<String> {
        parse_exec(exec)
    }

    #[test]
    fn plain_arguments_split_on_spaces() {
        assert_eq!(
            words("gnome-calculator --mode  basic"),
            ["gnome-calculator", "--mode", "basic"]
        );
    }

    #[test]
    fn field_codes_are_dropped_with_their_argument() {
        assert_eq!(words("cosmic-files %U"), ["cosmic-files"]);
        assert_eq!(words("app %f %F %u %i %c %k --flag"), ["app", "--flag"]);
        assert_eq!(words("app --file=%f"), ["app", "--file="]);
    }

    #[test]
    fn double_percent_is_a_literal_percent() {
        assert_eq!(words("printf 100%% %U"), ["printf", "100%"]);
    }

    #[test]
    fn quotes_keep_spaces_together() {
        assert_eq!(
            words(r#""/opt/My App/run" --title "two words" x"#),
            ["/opt/My App/run", "--title", "two words", "x"]
        );
    }

    #[test]
    fn quoted_empty_argument_survives() {
        assert_eq!(words(r#"app "" last"#), ["app", "", "last"]);
    }

    #[test]
    fn backslashes_escape_inside_quotes() {
        // Exec=app "say \"hi\" \$HOME \\\\ \`x\`" in the file: the key-file layer
        // halves the backslashes first, the quoting layer then unescapes.
        assert_eq!(
            words(r#"app "say \\"hi\\" \\$HOME \\\\ \\`x\\`""#),
            ["app", r#"say "hi" $HOME \ `x`"#]
        );
    }

    #[test]
    fn escaped_spaces_stay_in_one_argument() {
        // `\\` in the file is one backslash, which then escapes the space.
        assert_eq!(words(r"app My\\ File"), ["app", "My File"]);
        // `\s` is just a space character and still separates arguments.
        assert_eq!(words(r"app My\sFile"), ["app", "My", "File"]);
    }

    #[test]
    fn a_quoted_field_code_is_dropped_too() {
        assert_eq!(words(r#"app "%U" x"#), ["app", "x"]);
    }

    #[test]
    fn a_desktop_file_with_a_quoted_program_path_keeps_the_path_whole() {
        let dir = std::env::temp_dir().join(format!("faro launch {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("app.desktop");
        std::fs::write(
            &file,
            format!(
                "[Desktop Entry]\nType=Application\nName=App\nExec=\"/opt/My App/run\" --flag %U\nPath={}\n",
                dir.display()
            ),
        )
        .unwrap();
        let command = LaunchCommand::from_file(&file);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            command.unwrap(),
            LaunchCommand {
                program: "/opt/My App/run".into(),
                args: vec!["--flag".into()],
                working_dir: Some(dir),
            }
        );
    }

    #[test]
    fn single_quotes_keep_their_contents_as_one_argument() {
        assert_eq!(words("sh -c 'foo  \"bar\" $x'"), ["sh", "-c", "foo  \"bar\" $x"]);
    }

    #[test]
    fn launching_a_desktop_file_runs_its_exec_line() {
        let dir = std::env::temp_dir().join(format!("faro launch run {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("it ran");
        let file = dir.join("touch.desktop");
        std::fs::write(
            &file,
            format!(
                "[Desktop Entry]\nType=Application\nName=Touch\nExec=touch \"{}\" %U\n",
                marker.display()
            ),
        )
        .unwrap();
        launch_desktop_file(&file).unwrap();
        let ran = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            marker.exists()
        });
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(ran, "the Exec program did not run within 2 s");
    }

    #[test]
    fn terminal_apps_run_in_terminal_env_or_the_first_installed_terminal() {
        let none = |_: &str| false;
        assert_eq!(
            terminal_prefix(Some("wezterm"), none),
            Some(vec!["wezterm".into(), "-e".into()])
        );
        assert_eq!(
            terminal_prefix(Some("kitty --single-instance"), none),
            Some(vec!["kitty".into(), "--single-instance".into()])
        );
        assert_eq!(
            terminal_prefix(Some("/usr/bin/gnome-terminal"), none),
            Some(vec!["/usr/bin/gnome-terminal".into(), "--".into()])
        );
        assert_eq!(
            terminal_prefix(Some("  "), |p| p == "xterm"),
            Some(vec!["xterm".into(), "-e".into()])
        );
        let installed = |p: &str| matches!(p, "kitty" | "xterm" | "gnome-terminal");
        assert_eq!(terminal_prefix(None, installed), Some(vec!["kitty".into()]));
        assert_eq!(
            terminal_prefix(None, |p| p == "gnome-terminal"),
            Some(vec!["gnome-terminal".into(), "--".into()])
        );
        assert_eq!(terminal_prefix(None, none), None);
    }

    #[test]
    fn the_notification_reads_as_sentences_with_markup_escaped() {
        let err = anyhow::anyhow!("No such file").context("Could not run a&b <x>");
        assert_eq!(
            notification_body(&err),
            "Could not run a&amp;b &lt;x&gt;. No such file."
        );
    }

    #[test]
    fn the_settings_program_beside_faro_wins_over_path() {
        let exists = |p: &Path| p == Path::new("/opt/faro/faro-settings") || p == Path::new("/usr/bin/faro-settings");
        let found = find_program(
            SETTINGS_PROGRAM,
            Some(Path::new("/opt/faro/faro")),
            Some("/usr/bin".as_ref()),
            exists,
        );
        assert_eq!(found, Some(PathBuf::from("/opt/faro/faro-settings")));
    }

    #[test]
    fn the_settings_program_is_found_on_path_when_not_beside_faro() {
        let exists = |p: &Path| p == Path::new("/usr/local/bin/faro-settings");
        let found = find_program(
            SETTINGS_PROGRAM,
            Some(Path::new("/opt/faro/faro")),
            Some("/usr/bin:/usr/local/bin".as_ref()),
            exists,
        );
        assert_eq!(found, Some(PathBuf::from("/usr/local/bin/faro-settings")));
    }

    #[test]
    fn a_missing_settings_program_is_none() {
        assert_eq!(
            find_program(
                SETTINGS_PROGRAM,
                Some(Path::new("/opt/faro/faro")),
                Some("/usr/bin".as_ref()),
                |_| false
            ),
            None
        );
        assert_eq!(find_program(SETTINGS_PROGRAM, None, None, |_| true), None);
    }

    #[test]
    fn a_detached_command_runs_in_the_root_directory_unless_given_one() {
        let dir = std::env::temp_dir().join(format!("faro-detached-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (default_out, given_out) = (dir.join("default"), dir.join("given"));
        let record = |out: &Path| format!("pwd > '{}'", out.display());

        spawn_detached(Command::new("sh").arg("-c").arg(record(&default_out))).unwrap();
        spawn_detached(Command::new("sh").arg("-c").arg(record(&given_out)).current_dir(&dir)).unwrap();

        let read = |out: &Path| {
            for _ in 0..200 {
                if let Ok(text) = std::fs::read_to_string(out)
                    && !text.is_empty()
                {
                    return text.trim().to_owned();
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("{} was not written within 2 s", out.display());
        };
        let (default_dir, given_dir) = (read(&default_out), read(&given_out));
        let expected = std::fs::canonicalize(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(default_dir, "/");
        assert_eq!(Path::new(&given_dir), expected);
    }

    #[test]
    fn a_failing_command_reports_what_it_printed_or_its_exit_code() {
        let wait = std::time::Duration::from_secs(5);
        let err = run_to_completion(Command::new("sh").args(["-c", "echo no daemon >&2; exit 3"]), wait).unwrap_err();
        assert_eq!(err.to_string(), "no daemon");
        let err = run_to_completion(Command::new("sh").args(["-c", "exit 4"]), wait).unwrap_err();
        assert_eq!(err.to_string(), "exit code 4");
        run_to_completion(&mut Command::new("true"), wait).unwrap();
    }

    #[test]
    fn a_command_that_outlasts_the_timeout_is_killed_and_reported() {
        let started = std::time::Instant::now();
        let err =
            run_to_completion(Command::new("sleep").arg("30"), std::time::Duration::from_millis(200)).unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_activation_token_reaches_the_started_program_as_an_environment_variable() {
        let dir = std::env::temp_dir().join(format!("faro-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("token");
        let script = format!("printf %s \"$XDG_ACTIVATION_TOKEN\" > '{}'", out.display());

        spawn_with_env(Path::new("/bin/sh"), &["-c", &script], Some("tok-123")).unwrap();

        let mut token = String::new();
        for _ in 0..200 {
            token = std::fs::read_to_string(&out).unwrap_or_default();
            if !token.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(token, "tok-123");
    }

    #[test]
    fn a_program_that_cannot_start_is_an_error() {
        let err = spawn_detached(&mut Command::new("/nonexistent/faro-test-program")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn a_started_program_is_not_a_child_of_faro() {
        let dir = std::env::temp_dir().join(format!("faro-ppid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("ppid");
        let script = format!("printf %s \"$PPID\" > '{}.tmp' && mv '{0}.tmp' '{0}'", out.display());

        spawn_detached(Command::new("/bin/sh").args(["-c", &script])).unwrap();

        let mut ppid = String::new();
        for _ in 0..200 {
            ppid = std::fs::read_to_string(&out).unwrap_or_default();
            if !ppid.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!ppid.is_empty(), "the program never ran");
        assert_ne!(ppid, std::process::id().to_string());
    }

    #[test]
    fn a_token_faro_was_launched_with_does_not_reach_programs_it_starts() {
        let dir = std::env::temp_dir().join(format!("faro-stale-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("env");
        let script = format!(
            "printf '%s|%s' \"${{XDG_ACTIVATION_TOKEN-unset}}\" \"${{DESKTOP_STARTUP_ID-unset}}\" > '{}'",
            out.display()
        );

        // SAFETY: no other test reads or writes these two variables in this
        // process, and std's own environment readers hold its env lock.
        unsafe {
            std::env::set_var("XDG_ACTIVATION_TOKEN", "spent-launcher-token");
            std::env::set_var("DESKTOP_STARTUP_ID", "spent-startup-id");
        }
        let spawned = spawn_with_env(Path::new("/bin/sh"), &["-c", &script], None);
        unsafe {
            std::env::remove_var("XDG_ACTIVATION_TOKEN");
            std::env::remove_var("DESKTOP_STARTUP_ID");
        }
        spawned.unwrap();

        let mut seen = String::new();
        for _ in 0..200 {
            seen = std::fs::read_to_string(&out).unwrap_or_default();
            if !seen.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen, "unset|unset");
    }
}
