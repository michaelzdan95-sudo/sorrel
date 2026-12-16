//! The standard library's namespaces: `fs::read(...)`, `time::format(...)`,
//! `http::get(...)`. Their types are in `types.rs` (`std_call`).

use crate::diag::Span;
use crate::interp::{rt_err, rt_err_help, Interp, R};
use crate::value::Value;

/// Each namespace and the functions in it.
pub const MODULES: &[(&str, &[&str])] = &[
    ("fs", &["read", "write", "append", "exists", "is_dir", "list", "make_dir", "remove", "copy", "rename"]),
    ("time", &["now", "today", "format", "parse", "sleep"]),
    ("http", &["get", "post"]),
];

/// The functions of namespace `m`, if it is one.
pub fn module(m: &str) -> Option<&'static [&'static str]> {
    MODULES.iter().find(|(n, _)| *n == m).map(|(_, fs)| *fs)
}

fn text(v: &Value, what: &str, f: &str, span: Span) -> R<String> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        other => {
            rt_err(format!("`{f}` expects {what} to be text, but got {} `{}`", other.type_name(), other.short()), span)
        }
    }
}

fn number(v: &Value, what: &str, f: &str, span: Span) -> R<f64> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Float(x) => Ok(*x),
        other => rt_err(
            format!("`{f}` expects {what} to be a number, but got {} `{}`", other.type_name(), other.short()),
            span,
        ),
    }
}

fn count(f: &str, args: &[Value], n: usize, what: &str, span: Span) -> R<()> {
    if args.len() == n {
        Ok(())
    } else {
        rt_err(format!("`{f}` takes {what}"), span)
    }
}

/// `Ok(())`, or `Err(message)` naming the path, from an I/O result.
fn done<T>(r: std::io::Result<T>, doing: &str, path: &str) -> Value {
    match r {
        Ok(_) => Value::ok(Value::Unit),
        Err(e) => Value::err(Value::str(&io_message(doing, path, &e))),
    }
}

/// "couldn't read notes.txt: there's no file or folder with that name".
fn io_message(doing: &str, path: &str, e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    let why = match e.kind() {
        NotFound => "there's no file or folder with that name".to_string(),
        PermissionDenied => "permission denied".to_string(),
        AlreadyExists => "it already exists".to_string(),
        IsADirectory => "it's a folder, not a file".to_string(),
        NotADirectory => "part of the path is a file, not a folder".to_string(),
        DirectoryNotEmpty => "the folder isn't empty".to_string(),
        _ => e.to_string(),
    };
    format!("couldn't {doing} {path}: {why}")
}

pub fn call(it: &mut Interp, m: &str, name: &str, args: Vec<Value>, span: Span) -> R<Value> {
    let _ = it;
    let f = format!("{m}::{name}");
    let f = f.as_str();
    match (m, name) {
        // ------------------------------------------------------------ fs
        ("fs", "read") => {
            count(f, &args, 1, "1 argument: the path", span)?;
            let path = text(&args[0], "the path", f, span)?;
            Ok(match std::fs::read_to_string(&path) {
                Ok(s) => Value::ok(Value::str(&s)),
                Err(e) => Value::err(Value::str(&io_message("read", &path, &e))),
            })
        }
        ("fs", "write") | ("fs", "append") => {
            count(f, &args, 2, "2 arguments: the path and the text", span)?;
            let path = text(&args[0], "the path", f, span)?;
            let body = text(&args[1], "the text", f, span)?;
            let r = if name == "write" {
                std::fs::write(&path, body.as_bytes())
            } else {
                use std::io::Write;
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .and_then(|mut file| file.write_all(body.as_bytes()))
            };
            Ok(done(r, if name == "write" { "write" } else { "add to" }, &path))
        }
        ("fs", "exists") | ("fs", "is_dir") => {
            count(f, &args, 1, "1 argument: the path", span)?;
            let path = std::path::PathBuf::from(text(&args[0], "the path", f, span)?);
            Ok(Value::Bool(if name == "exists" { path.exists() } else { path.is_dir() }))
        }
        ("fs", "list") => {
            count(f, &args, 1, "1 argument: the folder's path", span)?;
            let path = text(&args[0], "the path", f, span)?;
            let entries = std::fs::read_dir(&path).and_then(|rd| {
                let mut names = rd
                    .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
                    .collect::<std::io::Result<Vec<String>>>()?;
                names.sort();
                Ok(names)
            });
            Ok(match entries {
                Ok(names) => Value::ok(Value::list(names.iter().map(|n| Value::str(n)).collect())),
                Err(e) => Value::err(Value::str(&io_message("list", &path, &e))),
            })
        }
        ("fs", "make_dir") => {
            count(f, &args, 1, "1 argument: the folder's path", span)?;
            let path = text(&args[0], "the path", f, span)?;
            Ok(done(std::fs::create_dir_all(&path), "make the folder", &path))
        }
        ("fs", "remove") => {
            count(f, &args, 1, "1 argument: the path", span)?;
            let path = text(&args[0], "the path", f, span)?;
            // A folder only goes if it's empty: removing a whole tree by
            // accident is too easy.
            let r = if std::path::Path::new(&path).is_dir() {
                std::fs::remove_dir(&path)
            } else {
                std::fs::remove_file(&path)
            };
            Ok(done(r, "remove", &path))
        }
        ("fs", "copy") | ("fs", "rename") => {
            count(f, &args, 2, "2 arguments: where from and where to", span)?;
            let from = text(&args[0], "where from", f, span)?;
            let to = text(&args[1], "where to", f, span)?;
            let r = if name == "copy" { std::fs::copy(&from, &to).map(|_| ()) } else { std::fs::rename(&from, &to) };
            Ok(done(r, name, &from))
        }

        // ------------------------------------------------------------ time
        ("time", "now") => {
            count(f, &args, 0, "no arguments", span)?;
            Ok(Value::Float(crate::builtins::now()))
        }
        ("time", "today") => {
            count(f, &args, 0, "no arguments", span)?;
            Ok(Value::str(&format_time(crate::builtins::now(), "%Y-%m-%d").unwrap_or_default()))
        }
        ("time", "format") => {
            count(f, &args, 2, "2 arguments: the time and the pattern, like `\"%Y-%m-%d\"`", span)?;
            let t = number(&args[0], "the time", f, span)?;
            let pattern = text(&args[1], "the pattern", f, span)?;
            match format_time(t, &pattern) {
                Ok(s) => Ok(Value::str(&s)),
                Err(e) => rt_err_help(e, span, PATTERN_HELP),
            }
        }
        ("time", "parse") => {
            count(f, &args, 2, "2 arguments: the text and the pattern, like `\"%Y-%m-%d\"`", span)?;
            let s = text(&args[0], "the text", f, span)?;
            let pattern = text(&args[1], "the pattern", f, span)?;
            Ok(match parse_time(&s, &pattern) {
                Ok(t) => Value::ok(Value::Float(t)),
                Err(e) => Value::err(Value::str(&e)),
            })
        }
        ("time", "sleep") => {
            count(f, &args, 1, "1 argument: how many seconds to wait", span)?;
            let secs = number(&args[0], "the seconds", f, span)?;
            if !(0.0..=1e9).contains(&secs) {
                return rt_err(format!("`time::sleep` can't wait {secs} seconds"), span);
            }
            if cfg!(target_arch = "wasm32") {
                return rt_err("`time::sleep` doesn't work in the browser playground", span);
            }
            crate::output::flush();
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
            Ok(Value::Unit)
        }

        // ------------------------------------------------------------ http
        ("http", "get") => {
            count(f, &args, 1, "1 argument: the address, like `\"https://example.com\"`", span)?;
            let url = text(&args[0], "the address", f, span)?;
            Ok(request(&url, None))
        }
        ("http", "post") => {
            count(f, &args, 2, "2 arguments: the address and the body to send", span)?;
            let url = text(&args[0], "the address", f, span)?;
            let body = text(&args[1], "the body", f, span)?;
            Ok(request(&url, Some(&body)))
        }
        _ => rt_err(format!("`{f}` doesn't exist"), span),
    }
}

// ---------------------------------------------------------------- time

pub const PATTERN_HELP: &str = "patterns can use %Y (year), %m (month), %d (day), %H (hour), %M (minute), \
     %S (second), %j (day of the year), %a / %A (weekday), %b / %B (month name), %y (2-digit year) and %%";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];

/// The (year, month, day) of a day counted from 1970-01-01.
/// (Howard Hinnant's `civil_from_days`.)
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The day number (from 1970-01-01) of a date. (`days_from_civil`.)
fn days_from(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn month_days(y: i64, m: i64) -> i64 {
    match m {
        2 if leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Write the time `t` (seconds since 1970, UTC) using `pattern`.
pub fn format_time(t: f64, pattern: &str) -> Result<String, String> {
    if !t.is_finite() || t.abs() > 1e14 {
        return Err(format!("{t} is too far from 1970 to be a date"));
    }
    let secs = t.floor() as i64;
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    let (hh, mm, ss) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
    let mut out = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&y.to_string()),
            Some('y') => out.push_str(&format!("{:02}", y.rem_euclid(100))),
            Some('m') => out.push_str(&format!("{m:02}")),
            Some('d') => out.push_str(&format!("{d:02}")),
            Some('H') => out.push_str(&format!("{hh:02}")),
            Some('M') => out.push_str(&format!("{mm:02}")),
            Some('S') => out.push_str(&format!("{ss:02}")),
            Some('j') => out.push_str(&format!("{:03}", days - days_from(y, 1, 1) + 1)),
            Some('A') => out.push_str(WEEKDAYS[days.rem_euclid(7) as usize]),
            Some('a') => out.push_str(&WEEKDAYS[days.rem_euclid(7) as usize][..3]),
            Some('B') => out.push_str(MONTHS[(m - 1) as usize]),
            Some('b') => out.push_str(&MONTHS[(m - 1) as usize][..3]),
            Some('%') => out.push('%'),
            Some(other) => return Err(format!("`%{other}` isn't something a time pattern can show")),
            None => return Err("a time pattern can't end with `%`".into()),
        }
    }
    Ok(out)
}

/// Read a time written with `pattern`; seconds since 1970, UTC.
pub fn parse_time(s: &str, pattern: &str) -> Result<f64, String> {
    let mut specs = pattern.chars();
    while let Some(c) = specs.next() {
        if c == '%' {
            match specs.next() {
                Some('Y' | 'm' | 'd' | 'H' | 'M' | 'S' | '%') => {}
                Some(other) => {
                    return Err(format!("`%{other}` can't be read; `time::parse` understands %Y %m %d %H %M %S"))
                }
                None => return Err("a time pattern can't end with `%`".into()),
            }
        }
    }
    let bad = || format!("`{s}` doesn't match the pattern `{pattern}`");
    let (mut y, mut mo, mut d, mut hh, mut mi, mut ss) = (1970, 1, 1, 0, 0, 0);
    let mut input = s.chars().peekable();
    let mut pat = pattern.chars();
    while let Some(c) = pat.next() {
        if c != '%' {
            if input.next() != Some(c) {
                return Err(bad());
            }
            continue;
        }
        let spec = pat.next().ok_or("a time pattern can't end with `%`")?;
        if spec == '%' {
            if input.next() != Some('%') {
                return Err(bad());
            }
            continue;
        }
        let width = match spec {
            'Y' => 4,
            'm' | 'd' | 'H' | 'M' | 'S' => 2,
            other => return Err(format!("`%{other}` can't be read; `time::parse` understands %Y %m %d %H %M %S")),
        };
        let mut digits = String::new();
        while digits.len() < width {
            match input.peek() {
                Some(c) if c.is_ascii_digit() => digits.push(input.next().unwrap_or('0')),
                _ => break,
            }
        }
        let n: i64 = digits.parse().map_err(|_| bad())?;
        match spec {
            'Y' => y = n,
            'm' => mo = n,
            'd' => d = n,
            'H' => hh = n,
            'M' => mi = n,
            _ => ss = n,
        }
    }
    if input.next().is_some() {
        return Err(bad());
    }
    if !(1..=12).contains(&mo) {
        return Err(format!("`{s}`: there's no month {mo}"));
    }
    if d < 1 || d > month_days(y, mo) {
        return Err(format!("`{s}`: {} {y} has no day {d}", MONTHS[(mo - 1) as usize]));
    }
    if hh > 23 || mi > 59 || ss > 59 {
        return Err(format!("`{s}` isn't a time of day"));
    }
    Ok((days_from(y, mo, d) * 86_400 + hh * 3600 + mi * 60 + ss) as f64)
}

// ---------------------------------------------------------------- http

/// A web request, made with the `curl` program, which comes with macOS,
/// Windows 10 and later, and nearly every Linux. `Ok(body)` for a success
/// (status 200 to 299), `Err(message)` otherwise.
fn request(url: &str, body: Option<&str>) -> Value {
    let fail = |m: String| Value::err(Value::str(&m));
    if cfg!(target_arch = "wasm32") {
        return fail("web requests don't work in the browser playground".into());
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return fail(format!("`{url}` isn't a web address; it should start with `https://` or `http://`"));
    }
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["--silent", "--show-error", "--location", "--max-time", "60", "--write-out", "\n%{http_code}"]);
    if let Some(b) = body {
        cmd.args(["--header", "Content-Type: application/json", "--data-binary", "@-"]);
        let _ = b; // sent on stdin below
    }
    cmd.arg("--").arg(url);
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            return fail(
                "web requests need the `curl` program, which isn't installed (or can't be found) on this computer"
                    .into(),
            )
        }
    };
    if let (Some(b), Some(mut stdin)) = (body, child.stdin.take()) {
        use std::io::Write;
        let _ = stdin.write_all(b.as_bytes());
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => return fail(format!("the request to {url} failed: {e}")),
    };
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let why = why
            .trim()
            .trim_start_matches("curl: ")
            .trim_start_matches(|c: char| c == '(' || c.is_ascii_digit() || c == ')')
            .trim();
        return fail(format!("couldn't reach {url}: {why}"));
    }
    let all = String::from_utf8_lossy(&out.stdout);
    let (text, status) = all.rsplit_once('\n').unwrap_or(("", &all));
    let status: u32 = status.trim().parse().unwrap_or(0);
    if (200..300).contains(&status) {
        Value::ok(Value::str(text))
    } else {
        fail(format!("{url} answered {status}{}", status_name(status).map(|n| format!(" ({n})")).unwrap_or_default()))
    }
}

fn status_name(code: u32) -> Option<&'static str> {
    Some(match code {
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        418 => "I'm a teapot",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        assert_eq!(format_time(0.0, "%Y-%m-%d %H:%M:%S %A").unwrap(), "1970-01-01 00:00:00 Thursday");
        let t = parse_time("2024-02-29 13:05:09", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(format_time(t, "%Y-%m-%d %H:%M:%S %a %b %j").unwrap(), "2024-02-29 13:05:09 Thu Feb 060");
        assert!(parse_time("2023-02-29", "%Y-%m-%d").is_err());
        assert_eq!(format_time(-86_400.0, "%Y-%m-%d").unwrap(), "1969-12-31");
        for days in [-800_000, -1, 0, 59, 11_016, 20_000, 2_000_000] {
            let (y, m, d) = civil(days);
            assert_eq!(days_from(y, m, d), days);
        }
    }
}
