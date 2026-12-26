//! Stands in for codex, claude and opencode in tests. It contacts nothing.
//! `<name>.mode` beside it changes what `--version` does, and `<name>.ran`
//! gets one byte for each start.
use std::{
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

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg.ends_with(".js")) {
        args.remove(0); // Playing the part of `node script.js ...`.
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
