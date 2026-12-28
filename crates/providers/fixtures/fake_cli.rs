//! Stands in for codex, claude and opencode in tests. It contacts nothing.
//! `<name>.mode` beside it changes what `--version` does, and `<name>.ran`
//! gets one byte for each start. `<name>.server` scripts `app-server`, and
//! `<name>.auth` holds the exit code and the answer of `auth status` or
//! `auth list`. `<name>.usage` holds the exit code (or `hang`) and stdout of
//! Claude's `-p /usage` read (optional `<name>.usage_err` writes to stderr),
//! and each call appends its details to `<name>.usage_calls`. `exec` adds what
//! it was given to `<name>.sent`, then prints `<name>.answer` after its first
//! line, the exit code or `hang`.
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, BufRead, Read, Write},
    process::{Command, exit},
    thread::sleep,
    time::Duration,
};

fn append(path: impl AsRef<std::path::Path>) {
    let file = fs::OpenOptions::new().create(true).append(true).open(path);
    file.unwrap().write_all(b".").unwrap();
}

/// Ends on its own, so a failing test leaves nothing running for long.
fn hang() -> ! {
    sleep(Duration::from_secs(30));
    exit(9)
}

/// The script is a list with one entry per start, and the last entry repeats.
/// Each entry maps a method to its answers, where again the last one repeats.
/// An answer is a list of messages, with "$id" for the ID of the request. A
/// text is written without a line break, and ends the server. Every message
/// received is added to `<name>.asked`.
fn serve(me: &std::path::Path) -> ! {
    let served = me.with_extension("served");
    let start = fs::read(&served).map_or(0, |all| all.len());
    append(served);
    let script = fs::read(me.with_extension("server")).unwrap();
    let script: Vec<HashMap<String, Vec<Vec<Value>>>> = serde_json::from_slice(&script).unwrap();
    let script = &script[start.min(script.len() - 1)];
    let mut asked = fs::OpenOptions::new();
    let asked = asked.create(true).append(true);
    let mut asked = asked.open(me.with_extension("asked")).unwrap();
    let mut out = io::stdout();
    let mut counts = HashMap::<String, usize>::new();
    let mut ready = false;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        writeln!(asked, "{line}").unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        let Some(method) = message["method"].as_str() else {
            continue;
        };
        if method == "initialized" {
            ready = true;
            continue;
        }
        let count = counts.entry(method.into()).or_default();
        let answers = script.get(method);
        let answer = match answers.map(|all| &all[(*count).min(all.len() - 1)]) {
            Some(answer) => answer.clone(),
            None if method == "initialize" => vec![json!({ "id": "$id", "result": {} })],
            None => vec![json!({ "id": "$id", "error": { "code": -32601, "message": "" } })],
        };
        *count += 1;
        if !ready && method != "initialize" {
            panic!("Not initialized");
        }
        for mut item in answer {
            if let Some(text) = item.as_str() {
                out.write_all(text.as_bytes()).unwrap();
                out.flush().unwrap();
                exit(1);
            }
            if item["id"] == "$id" {
                item["id"] = message["id"].clone();
            }
            writeln!(out, "{item}").unwrap();
        }
        out.flush().unwrap();
    }
    exit(0)
}

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg.ends_with(".js")) {
        args.remove(0); // Playing the part of `node script.js ...`.
    }
    if args
        == [
            "--safe-mode",
            "--setting-sources",
            "",
            "auth",
            "status",
            "--json",
        ]
    {
        args.drain(..3);
    }
    let me = env::current_exe().unwrap();
    append(me.with_extension("ran"));
    let mut out = io::stdout();
    match args.first().map(String::as_str) {
        Some("--version") => match fs::read_to_string(me.with_extension("mode")).as_deref() {
            Ok("hang") => hang(),
            Ok(text) => print!("{text}"),
            Err(_) => println!("fake-cli 1.2.3"),
        },
        Some("app-server") => serve(&me),
        Some("auth")
            if args[1..] == ["status", "--json"]
                || args[1..] == ["list"]
                || args[1..] == ["list", "--format", "json", "--standalone"] =>
        {
            let script = fs::read_to_string(me.with_extension("auth")).unwrap();
            let (code, answer) = script.split_once('\n').unwrap();
            print!("{answer}");
            out.flush().unwrap();
            exit(code.parse().unwrap());
        }
        Some("-p")
            if args[1..]
                == [
                    "/usage",
                    "--output-format",
                    "json",
                    "--safe-mode",
                    "--strict-mcp-config",
                    "--no-session-persistence",
                ] =>
        {
            let names = env::vars_os().map(|(name, _)| name.to_string_lossy().into_owned());
            let call = json!({
                "args": args,
                "tz": env::var("TZ").ok(),
                "environment": names.collect::<Vec<_>>(),
                "folder": env::current_dir().unwrap(),
                "files": fs::read_dir(".").unwrap().count(),
            });
            let mut log = fs::OpenOptions::new();
            let log = log.create(true).append(true);
            let mut log = log.open(me.with_extension("usage_calls")).unwrap();
            writeln!(log, "{call}").unwrap();
            if let Ok(warning) = fs::read_to_string(me.with_extension("usage_err")) {
                eprint!("{warning}");
            }
            let Ok(script) = fs::read_to_string(me.with_extension("usage")) else {
                exit(1);
            };
            let (code, answer) = script.split_once('\n').unwrap();
            print!("{answer}");
            out.flush().unwrap();
            if code == "hang" {
                hang();
            }
            exit(code.parse().unwrap());
        }
        Some("exec" | "-p" | "run") => {
            let mut input = String::new();
            io::stdin().read_to_string(&mut input).unwrap();
            let names = env::vars_os().map(|(name, _)| name.to_string_lossy().into_owned());
            let controls: HashMap<_, _> = env::vars_os()
                .filter(|(key, _)| {
                    key.to_string_lossy().starts_with("CLAUDE_CODE_")
                        || key.to_string_lossy().starts_with("OPENCODE_")
                })
                .map(|(k, v)| (k.into_string().unwrap(), v.into_string().unwrap()))
                .collect();
            let sent = json!({
                "args": args,
                "input": input,
                "controls": controls,
                "environment": names.collect::<Vec<_>>(),
                "folder": env::current_dir().unwrap(),
                "files": fs::read_dir(".").unwrap().count(),
            });
            let mut log = fs::OpenOptions::new();
            let log = log.create(true).append(true);
            let mut log = log.open(me.with_extension("sent")).unwrap();
            writeln!(log, "{sent}").unwrap();
            let script = fs::read_to_string(me.with_extension("answer")).unwrap();
            let (code, answer) = script.split_once('\n').unwrap();
            print!("{answer}");
            out.flush().unwrap();
            if code == "hang" {
                hang();
            }
            exit(code.parse().unwrap());
        }
        // Runs a status line the way a session does, after some milliseconds.
        Some("session") => {
            sleep(Duration::from_millis(args[1].parse().unwrap()));
            let ended = Command::new(&args[2]).args(&args[3..]).status().unwrap();
            exit(ended.code().unwrap_or(9));
        }
        Some("report") => {
            let mut input = String::new();
            io::stdin().read_to_string(&mut input).unwrap();
            let names: Vec<_> = env::vars_os().map(|(name, _)| name).collect();
            let files = fs::read_dir(".").unwrap().count();
            println!("{:?}\n{input:?}\n{files}\n{names:?}", &args[1..]);
        }
        Some("fail") => {
            eprintln!("{}", args[1]);
            exit(3);
        }
        Some("hang") => hang(),
        // A child that keeps writing, with or without a parent that waits.
        Some(mode @ ("tree" | "orphan")) => {
            #[allow(clippy::zombie_processes)]
            Command::new(me).args(["beat", &args[1]]).spawn().unwrap();
            while !fs::exists(&args[1]).unwrap() {
                sleep(Duration::from_millis(5));
            }
            if mode == "tree" {
                hang();
            }
            println!("done");
        }
        Some("beat") => {
            for _ in 0..1500 {
                append(&args[1]);
                sleep(Duration::from_millis(20));
            }
        }
        Some("flood") => while out.write_all(&[b'x'; 4096]).is_ok() {},
        Some("malformed") => out.write_all(&[0xff, 0xfe, b'\n']).unwrap(),
        Some("frames") => {
            for line in io::stdin().lock().lines() {
                match line.unwrap().as_str() {
                    "silent" => {}
                    "long" => out.write_all(&[b'x'; 4096]).unwrap(),
                    "partial" => {
                        out.write_all(b"{\"half").unwrap();
                        out.flush().unwrap();
                        exit(0);
                    }
                    line => writeln!(out, "got {line}").unwrap(),
                }
                out.flush().unwrap();
            }
        }
        _ => exit(2),
    }
}
