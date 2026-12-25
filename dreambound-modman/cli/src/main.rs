// modman cli

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use modman_core::{CodeMod, ModInfo, Mods, Paths, find_paths, launch, remote};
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
        /// needed for mods with code
        #[arg(long)]
        i_trust_this_person: bool,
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
    /// mod repos
    Repos,
    /// follow a github repo
    RepoAdd { repo: String },
    /// stop following a repo
    RepoRemove { repo: String },
    /// updates and new mods from repos
    Updates,
    /// install updates, all if no ids
    Update {
        ids: Vec<String>,
        /// needed for code mods that are not from us, name them too
        #[arg(long)]
        i_trust_this_person: bool,
    },
    /// install a mod from a repo
    Get {
        id: String,
        /// needed for code mods that are not from us
        #[arg(long)]
        i_trust_this_person: bool,
    },
    /// add the stock repo and install its mods
    FirstBoot,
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
        Command::Install { path, disabled, replace, i_trust_this_person } => {
            let mut mods = open()?;
            let id = mods.install(&path, !disabled, replace, i_trust_this_person).map_err(tell_flag)?;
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
        Command::Repos => {
            let repos = remote::repos(&paths.mods_dir);
            out(json!({ "ok": true, "repos": repos }), repos.join("\n"));
        }
        Command::RepoAdd { repo } => {
            let repo = remote::add_repo(&paths.mods_dir, &repo)?;
            out(json!({ "ok": true, "repo": repo }), format!("added {repo}"));
        }
        Command::RepoRemove { repo } => {
            remote::remove_repo(&paths.mods_dir, &repo)?;
            out(json!({ "ok": true, "removed": repo }), format!("removed {repo}"));
        }
        Command::Updates => {
            let check = remote::check(&paths.mods_dir);
            let mut lines: Vec<String> =
                check.updates.iter().map(|u| format!("{} {} -> {}", u.name, u.from, u.remote.version)).collect();
            lines.extend(check.available.iter().map(|r| format!("new: {} ({})", r.name, r.repo)));
            lines.extend(check.errors.iter().map(|e| format!("error: {e}")));
            let updates: Vec<Value> =
                check.updates.iter().map(|u| json!({ "id": u.id, "from": u.from, "to": u.remote.version })).collect();
            let available: Vec<Value> =
                check.available.iter().map(|r| json!({ "id": r.id, "name": r.name, "version": r.version, "repo": r.repo })).collect();
            let text = if lines.is_empty() { "up to date".into() } else { lines.join("\n") };
            out(json!({ "ok": check.errors.is_empty(), "updates": updates, "available": available, "errors": check.errors }), text);
        }
        Command::Update { ids, i_trust_this_person } => {
            let check = remote::check(&paths.mods_dir);
            if let Some(e) = check.errors.first() {
                bail!("{e}");
            }
            let mut done = Vec::new();
            for u in check.updates.iter().filter(|u| ids.is_empty() || ids.contains(&u.id)) {
                match remote::install(&paths.mods_dir, &u.remote, i_trust_this_person && ids.contains(&u.id)) {
                    Err(e) if e.is::<CodeMod>() => {
                        eprintln!("skipped {}:\n{e}\nto update it anyway: update {} --i-trust-this-person", u.id, u.id);
                        continue;
                    }
                    r => r?,
                };
                done.push(format!("{} {} -> {}", u.id, u.from, u.remote.version));
            }
            let text = if done.is_empty() { "nothing to update".into() } else { done.join("\n") };
            out(json!({ "ok": true, "updated": done }), text);
        }
        Command::Get { id, i_trust_this_person } => {
            let check = remote::check(&paths.mods_dir);
            let found = check.available.iter().find(|r| r.id.as_deref() == Some(id.as_str()) || r.name == id);
            let Some(r) = found else { bail!("{id} isn't in any repo, or is already installed") };
            let installed = remote::install(&paths.mods_dir, r, i_trust_this_person).map_err(tell_flag)?;
            out(json!({ "ok": true, "id": installed }), format!("installed {installed} {}", r.version));
        }
        Command::FirstBoot => {
            let done = remote::first_boot(&paths.mods_dir)?;
            out(json!({ "ok": true, "installed": done }), format!("installed {}", done.join(", ")));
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
        format!("textures  {}", m.has_textures),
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

fn tell_flag(e: anyhow::Error) -> anyhow::Error {
    if e.is::<CodeMod>() { anyhow::anyhow!("{e}\nIf you do, run this again with --i-trust-this-person") } else { e }
}
