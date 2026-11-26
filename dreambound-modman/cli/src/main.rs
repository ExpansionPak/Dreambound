// modman cli

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use modman_core::{ModInfo, Mods, Paths, find_paths, launch};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "modman", about = "kirby recomp mods", version)]
struct Cli {
    /// mods folder
    #[arg(long, global = true)]
    mods_dir: Option<PathBuf>,
    /// game folder
    #[arg(long, global = true)]
    game_dir: Option<PathBuf>,
    /// json output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// print paths
    Path,
    /// list mods
    List,
    /// mod details
    Info { id: String },
    /// enable
    Enable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// disable
    Disable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// load order
    Move {
        id: String,
        /// 1.., top, bottom, up, down
        to: String,
    },
    /// install folder or zip
    Install {
        path: PathBuf,
        /// leave disabled
        #[arg(long)]
        disabled: bool,
        /// overwrite
        #[arg(long)]
        replace: bool,
    },
    /// delete
    Remove { id: String },
    /// new mod
    New {
        id: String,
        #[arg(long)]
        name: Option<String>,
        /// with code/
        #[arg(long)]
        code: bool,
    },
    /// check, exit 2 on problems
    Check,
    /// run the game
    Launch,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    run(cli).unwrap_or_else(|e| {
        if json {
            println!("{}", json!({ "ok": false, "error": format!("{e:#}") }));
        } else {
            eprintln!("error: {e:#}");
        }
        ExitCode::FAILURE
    })
}

fn run(cli: Cli) -> Result<ExitCode> {
    let paths = find_paths(cli.mods_dir, cli.game_dir);
    let json = cli.json;
    let out = |value: Value, text: String| {
        if json {
            println!("{value}");
        } else if !text.is_empty() {
            println!("{text}");
        }
    };
    let open = || Mods::open(&paths.mods_dir);

    match cli.command {
        Command::Path => out(serde_json::to_value(&paths)?, path_text(&paths)),
        Command::List => {
            let infos = open()?.infos();
            out(json!({ "ok": true, "mods_dir": paths.mods_dir, "mods": infos }), list_text(&infos));
        }
        Command::Info { id } => {
            let info = open()?.info(&id)?;
            out(json!({ "ok": true, "mod": info }), info_text(&info));
        }
        Command::Enable { ids } => set_enabled(open()?, &ids, true, &out)?,
        Command::Disable { ids } => set_enabled(open()?, &ids, false, &out)?,
        Command::Move { id, to } => {
            let mut mods = open()?;
            let target = parse_position(&to, mods.position(&id)?, mods.ids().len())?;
            mods.move_to(&id, target)?;
            mods.save()?;
            let position = mods.position(&id)? + 1;
            out(json!({ "ok": true, "id": id, "position": position, "order": mods.ids() }), format!("{id} -> {position}"));
        }
        Command::Install { path, disabled, replace } => {
            let mut mods = open()?;
            let id = mods.install(&path, !disabled, replace)?;
            mods.save()?;
            let info = mods.info(&id)?;
            let state = if info.enabled { "enabled" } else { "disabled" };
            out(json!({ "ok": true, "mod": info }), format!("installed {id}, {state}{}", problems_suffix(&info)));
        }
        Command::Remove { id } => {
            let mut mods = open()?;
            mods.remove(&id)?;
            mods.save()?;
            out(json!({ "ok": true, "removed": id }), format!("removed {id}"));
        }
        Command::New { id, name, code } => {
            let mut mods = open()?;
            let folder = mods.create(&id, name.as_deref(), code)?;
            mods.save()?;
            out(json!({ "ok": true, "id": id, "folder": folder }), format!("made {}", folder.display()));
        }
        Command::Check => {
            let flagged: Vec<ModInfo> =
                open()?.infos().into_iter().filter(|m| !m.problems.is_empty() || !m.warnings.is_empty()).collect();
            let bad = flagged.iter().any(|m| m.enabled && !m.problems.is_empty());
            let report: Vec<Value> = flagged
                .iter()
                .map(|m| json!({ "id": m.id, "enabled": m.enabled, "problems": m.problems, "warnings": m.warnings }))
                .collect();
            let lines: Vec<String> = flagged
                .iter()
                .flat_map(|m| {
                    let problems = m.problems.iter().map(move |p| format!("{}: {p}", m.id));
                    problems.chain(m.warnings.iter().map(move |w| format!("{}: warning: {w}", m.id)))
                })
                .collect();
            let text = if lines.is_empty() { "ok".into() } else { lines.join("\n") };
            out(json!({ "ok": !bad, "mods": report }), text);
            if bad {
                return Ok(ExitCode::from(2));
            }
        }
        Command::Launch => {
            let pid = launch(&paths)?;
            out(json!({ "ok": true, "pid": pid, "exe": paths.game_exe }), format!("started pid {pid}"));
        }
    }
    Ok(ExitCode::SUCCESS)
}

// 0-based
fn parse_position(to: &str, current: usize, len: usize) -> Result<usize> {
    let last = len.saturating_sub(1);
    Ok(match to {
        "top" => 0,
        "bottom" => last,
        "up" => current.saturating_sub(1),
        "down" => (current + 1).min(last),
        n => match n.parse::<usize>() {
            Ok(n) if n >= 1 => n - 1,
            _ => bail!("bad position {n:?}"),
        },
    })
}

fn set_enabled(mut mods: Mods, ids: &[String], enabled: bool, out: &dyn Fn(Value, String)) -> Result<()> {
    for id in ids {
        mods.set_enabled(id, enabled)?;
    }
    mods.save()?;
    let infos: Vec<ModInfo> = ids.iter().map(|id| mods.info(id)).collect::<Result<_>>()?;
    let verb = if enabled { "enabled" } else { "disabled" };
    let text = infos.iter().map(|i| format!("{verb} {}{}", i.id, problems_suffix(i))).collect::<Vec<_>>().join("\n");
    out(json!({ "ok": true, "mods": infos }), text);
    Ok(())
}

fn problems_suffix(info: &ModInfo) -> String {
    if info.problems.is_empty() { String::new() } else { format!(" ({})", info.problems.join("; ")) }
}

fn path_text(paths: &Paths) -> String {
    let opt = |p: &Option<PathBuf>| p.as_ref().map_or("-".into(), |p| p.display().to_string());
    format!("mods  {}\ngame  {}\nexe   {}", paths.mods_dir.display(), opt(&paths.game_dir), opt(&paths.game_exe))
}

fn list_text(infos: &[ModInfo]) -> String {
    if infos.is_empty() {
        return "no mods".into();
    }
    let line = |m: &ModInfo| {
        let mark = if m.enabled { "x" } else { " " };
        let line = format!("{:>2} [{mark}] {}  {}  {}  {}", m.position + 1, m.id, m.version(), m.display_name(), m.mark());
        line.trim_end().to_string()
    };
    infos.iter().map(line).collect::<Vec<_>>().join("\n")
}

fn info_text(m: &ModInfo) -> String {
    let mut lines = vec![
        format!("{} {}", m.display_name(), m.version()),
        format!("id        {}", m.id),
        format!("enabled   {}", m.enabled),
        format!("position  {}", m.position + 1),
        format!("folder    {}", m.folder.display()),
        format!("files     {}", m.has_files),
        format!("code      {}", m.has_code),
    ];
    if let Some(man) = &m.manifest {
        for (label, list) in [("authors  ", &man.authors), ("depends  ", &man.depends), ("conflicts", &man.conflicts)] {
            if !list.is_empty() {
                lines.push(format!("{label} {}", list.join(", ")));
            }
        }
        if let Some(d) = &man.description {
            lines.push(String::new());
            lines.push(d.clone());
        }
    }
    lines.extend(m.problems.iter().map(|p| format!("! {p}")));
    lines.extend(m.warnings.iter().map(|w| format!("~ {w}")));
    lines.join("\n")
}
