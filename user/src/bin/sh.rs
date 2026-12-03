//! sh: the Niko OS shell.
//!
//! ```text
//! cmd arg 'quoted arg' "another one"
//! cmd > file      cmd >> file      cmd < file
//! a | b | c       a ; b           a && b          a &   (background)
//! cd DIR   exit [N]   help
//! ```
//!
//! `sh -c "command line"` runs one line; `sh FILE` runs a script.
#![no_std]
#![no_main]

use user_lib::abi::open::*;
use user_lib::fs::{self, File};
use user_lib::io::read_line_fd;
use user_lib::prelude::*;
use user_lib::process::{describe_status, exec, exit, fork, waitpid};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Pipe,
    Less,
    Great,
    GreatGreat,
    Amp,
    AndAnd,
    Semi,
}

fn tokenize(line: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'#' => break, // comment
            b'|' => {
                toks.push(Tok::Pipe);
                i += 1;
            }
            b'<' => {
                toks.push(Tok::Less);
                i += 1;
            }
            b'>' => {
                if b.get(i + 1) == Some(&b'>') {
                    toks.push(Tok::GreatGreat);
                    i += 2;
                } else {
                    toks.push(Tok::Great);
                    i += 1;
                }
            }
            b'&' => {
                if b.get(i + 1) == Some(&b'&') {
                    toks.push(Tok::AndAnd);
                    i += 2;
                } else {
                    toks.push(Tok::Amp);
                    i += 1;
                }
            }
            b';' => {
                toks.push(Tok::Semi);
                i += 1;
            }
            _ => {
                let mut w = String::new();
                while i < b.len() && !b" \t\r\n|<>&;".contains(&b[i]) {
                    match b[i] {
                        q @ (b'\'' | b'"') => {
                            i += 1;
                            let start = i;
                            while i < b.len() && b[i] != q {
                                i += 1;
                            }
                            if i == b.len() {
                                return Err("unterminated quote".into());
                            }
                            w.push_str(&line[start..i]);
                            i += 1;
                        }
                        _ => {
                            let start = i;
                            while i < b.len() && !b" \t\r\n|<>&;'\"".contains(&b[i]) {
                                i += 1;
                            }
                            w.push_str(&line[start..i]);
                        }
                    }
                }
                toks.push(Tok::Word(w));
            }
        }
    }
    Ok(toks)
}

#[derive(Debug, Default)]
struct Cmd {
    argv: Vec<String>,
    input: Option<String>,
    output: Option<(String, bool)>, // (file, append)
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Sep {
    Seq,
    Bg,
    And,
}

/// A line is a list of pipelines separated by ; & &&
fn parse(toks: &[Tok]) -> Result<Vec<(Vec<Cmd>, Sep)>, String> {
    let mut out = Vec::new();
    let mut pipeline: Vec<Cmd> = Vec::new();
    let mut cmd = Cmd::default();
    let mut i = 0;
    let finish_cmd = |cmd: &mut Cmd, pipeline: &mut Vec<Cmd>| -> Result<(), String> {
        if cmd.argv.is_empty() {
            return Err("syntax error: missing command".into());
        }
        pipeline.push(core::mem::take(cmd));
        Ok(())
    };
    while i < toks.len() {
        match &toks[i] {
            Tok::Word(w) => cmd.argv.push(w.clone()),
            Tok::Less | Tok::Great | Tok::GreatGreat => {
                let file = match toks.get(i + 1) {
                    Some(Tok::Word(f)) => f.clone(),
                    _ => return Err("syntax error: missing file name after redirection".into()),
                };
                match &toks[i] {
                    Tok::Less => cmd.input = Some(file),
                    Tok::Great => cmd.output = Some((file, false)),
                    _ => cmd.output = Some((file, true)),
                }
                i += 1;
            }
            Tok::Pipe => finish_cmd(&mut cmd, &mut pipeline)?,
            Tok::Semi | Tok::Amp | Tok::AndAnd => {
                let sep = match &toks[i] {
                    Tok::Semi => Sep::Seq,
                    Tok::Amp => Sep::Bg,
                    _ => Sep::And,
                };
                if cmd.argv.is_empty() && pipeline.is_empty() {
                    if sep == Sep::Seq {
                        i += 1;
                        continue;
                    }
                    return Err("syntax error near '&'".into());
                }
                finish_cmd(&mut cmd, &mut pipeline)?;
                out.push((core::mem::take(&mut pipeline), sep));
            }
        }
        i += 1;
    }
    if !cmd.argv.is_empty() || !pipeline.is_empty() {
        finish_cmd(&mut cmd, &mut pipeline)?;
        out.push((pipeline, Sep::Seq));
    }
    Ok(out)
}

fn resolve(prog: &str) -> String {
    if prog.contains('/') {
        String::from(prog)
    } else {
        format!("/bin/{}", prog)
    }
}

/// In the child: set up redirections and exec. Never returns.
fn child_exec(cmd: &Cmd) -> ! {
    if let Some(f) = &cmd.input {
        match File::open_read(f) {
            Ok(file) => {
                let _ = fs::dup2(file.fd(), 0);
            }
            Err(e) => {
                eprintln!("sh: {}: {}", f, e);
                exit(1);
            }
        }
    }
    if let Some((f, append)) = &cmd.output {
        let flags = O_WRONLY | O_CREAT | if *append { O_APPEND } else { O_TRUNC };
        match File::open(f, flags) {
            Ok(file) => {
                let _ = fs::dup2(file.fd(), 1);
            }
            Err(e) => {
                eprintln!("sh: {}: {}", f, e);
                exit(1);
            }
        }
    }
    let args: Vec<&str> = cmd.argv.iter().map(|s| s.as_str()).collect();
    let path = resolve(args[0]);
    let e = exec(&path, &args);
    eprintln!("sh: {}: {}", args[0], e);
    exit(127);
}

fn builtin(cmd: &Cmd, status: &mut i32) -> bool {
    match cmd.argv[0].as_str() {
        "cd" => {
            let dir = cmd.argv.get(1).map(|s| s.as_str()).unwrap_or("/");
            *status = match fs::chdir(dir) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("cd: {}: {}", dir, e);
                    1
                }
            };
            true
        }
        "exit" => {
            let code = cmd.argv.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            exit(code);
        }
        "help" => {
            println!("Niko OS shell. Built-ins: cd, exit, help.");
            println!("Syntax: a | b, a > f, a >> f, a < f, a ; b, a && b, a &, 'quotes'.");
            if let Ok(entries) = fs::read_dir("/bin") {
                let mut names: Vec<String> =
                    entries.iter().map(|e| e.name().to_string()).filter(|n| n != "." && n != "..").collect();
                names.sort();
                println!("Programs in /bin: {}", names.join(" "));
            }
            *status = 0;
            true
        }
        _ => false,
    }
}

fn report(argv0: &str, st: i32) {
    if let Some(d) = describe_status(st) {
        eprintln!("sh: {}: {}", argv0, d);
    }
}

/// Run a pipeline; returns the status of its last command (0 for
/// background jobs).
fn run_pipeline(cmds: &[Cmd], background: bool) -> i32 {
    let mut status = 0;
    if cmds.len() == 1 && !background && builtin(&cmds[0], &mut status) {
        return status;
    }
    let mut pids = Vec::new();
    let mut prev_read: Option<File> = None;
    for (i, cmd) in cmds.iter().enumerate() {
        let last = i + 1 == cmds.len();
        let pipe = if last {
            None
        } else {
            match fs::pipe() {
                Ok(p) => Some(p),
                Err(e) => {
                    eprintln!("sh: pipe: {}", e);
                    return 1;
                }
            }
        };
        match fork() {
            Ok(0) => {
                if let Some(r) = prev_read.take() {
                    let _ = fs::dup2(r.fd(), 0);
                }
                if let Some((r, w)) = pipe {
                    let _ = fs::dup2(w.fd(), 1);
                    drop(r);
                    drop(w);
                }
                child_exec(cmd);
            }
            Ok(pid) => pids.push(pid),
            Err(e) => {
                eprintln!("sh: fork: {}", e);
                return 1;
            }
        }
        prev_read = pipe.map(|(r, w)| {
            drop(w);
            r
        });
    }
    drop(prev_read);
    if background {
        println!("[{}]", pids.last().unwrap_or(&0));
        return 0;
    }
    for (i, &pid) in pids.iter().enumerate() {
        if let Ok(Some((_, st))) = waitpid(Some(pid), false) {
            if i + 1 == pids.len() {
                status = st;
                report(&cmds[i].argv[0], st);
            }
        }
    }
    status
}

fn run_line(line: &str) -> i32 {
    let toks = match tokenize(line) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("sh: {}", e);
            return 2;
        }
    };
    let list = match parse(&toks) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("sh: {}", e);
            return 2;
        }
    };
    let mut status = 0;
    let mut skip = false;
    for (pipeline, sep) in list {
        if !skip {
            status = run_pipeline(&pipeline, sep == Sep::Bg);
        }
        skip = sep == Sep::And && status != 0;
    }
    // reap finished background jobs
    while let Ok(Some((pid, st))) = waitpid(None, true) {
        if st != 0 {
            eprintln!("[{}] exited with status {}", pid, st);
        }
    }
    status
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    if args.len() >= 3 && args[1] == "-c" {
        return run_line(&args[2..].join(" "));
    }
    let (fd, interactive) = if args.len() >= 2 {
        match File::open_read(args[1]) {
            Ok(f) => (f.into_fd(), false),
            Err(e) => {
                eprintln!("sh: {}: {}", args[1], e);
                return 127;
            }
        }
    } else {
        (0, true)
    };
    let mut status = 0;
    loop {
        if interactive {
            let cwd = fs::getcwd().unwrap_or_else(|_| String::from("?"));
            print!("niko:{}$ ", cwd);
        }
        match read_line_fd(fd) {
            Some(line) => status = run_line(&line),
            None => break,
        }
    }
    status
}
