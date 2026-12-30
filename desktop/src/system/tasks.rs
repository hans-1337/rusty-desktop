// SPDX-License-Identifier: GPL-3.0-only

//! Everything that runs, and how much of the computer it uses.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::Instant,
};

use rustix::process::{Pid, Signal, kill_process};

use crate::apps::App;

/// All processes of one program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub name: String,
    /// Every process with the time when it started. The number alone could
    /// belong to another process a moment later.
    pub processes: Vec<(i32, u64)>,
    /// From 0.0 to 1.0, where 1.0 is the whole processor.
    pub processor: f32,
    /// In bytes.
    pub memory: u64,
    /// It belongs to the user, who can end it.
    pub own: bool,
}

struct Process {
    id: i32,
    name: String,
    started: u64,
    /// Time on the processor, in ticks.
    ticks: u64,
    memory: u64,
    own: bool,
}

#[derive(Default)]
pub struct Tasks {
    last: Option<(Instant, HashMap<(i32, u64), u64>)>,
}

impl Tasks {
    /// The processor shows what happened since the last time.
    pub fn read(&mut self) -> Vec<Task> {
        let now = Instant::now();
        let processes = processes();
        let ticks = (processes.iter())
            .map(|process| ((process.id, process.started), process.ticks))
            .collect();
        let last = self.last.replace((now, ticks));
        let cores = std::thread::available_parallelism().map_or(1, |count| count.get());
        let second = rustix::param::clock_ticks_per_second() as f32 * cores as f32;
        let used = |process: &Process| {
            let (time, ticks) = last.as_ref()?;
            let before = ticks.get(&(process.id, process.started))?;
            let seconds = (now - *time).as_secs_f32().max(0.1);
            Some(process.ticks.saturating_sub(*before) as f32 / second / seconds)
        };
        let mut tasks: BTreeMap<(String, bool), Task> = BTreeMap::new();
        for process in processes {
            let share = used(&process).unwrap_or(0.0);
            let key = (process.name.clone(), process.own);
            let task = tasks.entry(key).or_default();
            task.processes.push((process.id, process.started));
            task.processor = (task.processor + share).min(1.0);
            task.memory += process.memory;
            task.own = process.own;
            task.name = process.name;
        }
        tasks.into_values().collect()
    }
}

fn processes() -> Vec<Process> {
    let me = rustix::process::getuid().as_raw();
    let folders = fs::read_dir("/proc").into_iter().flatten().flatten();
    folders
        .filter_map(|folder| {
            let id: i32 = folder.file_name().to_str()?.parse().ok()?;
            let path = folder.path();
            let own = folder.metadata().ok()?.uid() == me;
            let stat = fs::read_to_string(path.join("stat")).ok()?;
            let status = fs::read_to_string(path.join("status")).ok()?;
            let program = fs::read_link(path.join("exe")).ok();
            let mut process = parse(&stat, &status)?;
            // The name in `stat` is cut after 15 letters, and threads change it.
            if let Some(program) = program.and_then(|path| {
                let name = path.file_name()?.to_string_lossy().into_owned();
                // After an update, the file of a running program is gone.
                Some(name.trim_end_matches(" (deleted)").to_string())
            }) {
                process.name = script(&program, &path).unwrap_or(program);
            }
            (process.id, process.own) = (id, own);
            Some(process)
        })
        .collect()
}

/// Many programs are a script for one of these. Each has its own name, or ending
/// one would end all of them, and the desktop with them.
fn script(program: &str, process: &Path) -> Option<String> {
    let known = ["bash", "sh", "dash", "zsh", "fish", "perl", "ruby", "node"];
    if !known.contains(&program) && !program.starts_with("python") {
        return None;
    }
    let command = fs::read(process.join("cmdline")).ok()?;
    script_name(&String::from_utf8_lossy(&command))
}

fn script_name(command: &str) -> Option<String> {
    let mut arguments = command.split('\0').skip(1);
    let script = arguments.find(|argument| !argument.starts_with('-'))?;
    // Something else, like the text after "-c", isn't a file.
    let is_file = script.starts_with('/') && !script.contains(char::is_whitespace);
    is_file.then(|| {
        Some(
            Path::new(script)
                .file_name()?
                .to_string_lossy()
                .into_owned(),
        )
    })?
}

/// `None` for threads of the kernel, which have no memory.
fn parse(stat: &str, status: &str) -> Option<Process> {
    // The name is in brackets and can have spaces and brackets itself.
    let (start, rest) = stat.rsplit_once(')')?;
    let name = start.split_once('(')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
    let size = |key: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(key))?;
        line.split_whitespace().next()?.parse::<u64>().ok()
    };
    Some(Process {
        id: 0,
        name: name.into(),
        started: number(19)?,
        ticks: number(11)? + number(12)?,
        // Without files, which many programs share.
        memory: (size("RssAnon:")? + size("RssShmem:").unwrap_or(0)) * 1024,
        own: false,
    })
}

/// Asks the programs to end, or doesn't ask.
pub fn end(task: &Task, force: bool) -> Result<(), String> {
    let signal = if force { Signal::KILL } else { Signal::TERM };
    let mut result = Ok(());
    for (id, started) in &task.processes {
        let still = fs::read_to_string(format!("/proc/{id}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')?
                    .1
                    .split_whitespace()
                    .nth(19)?
                    .parse()
                    .ok()
            });
        if still != Some(*started) {
            continue;
        }
        let Some(pid) = Pid::from_raw(*id).filter(|_| *id > 1) else {
            continue;
        };
        match kill_process(pid, signal) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => {}
            Err(err) => result = Err(format!("{}: {err}", task.name)),
        }
    }
    result
}

/// Without these, the desktop itself would be gone.
pub fn is_desktop(name: &str) -> bool {
    let needed = [
        "cosmic-comp",
        "taskbar",
        "systemd",
        "dbus-daemon",
        "dbus-broker",
        "dbus-broker-launch",
        "Xwayland",
        "pipewire",
        "pipewire-pulse",
        "wireplumber",
        "rusty-lock",
        "(sd-pam)",
    ];
    needed.contains(&name) || name.starts_with("rusty-desktop")
}

/// The app that this program belongs to, for its name and its icon.
pub fn app_of<'a>(name: &str, apps: &'a [App]) -> Option<&'a App> {
    let program = |app: &App| -> Option<String> {
        let first = app.command.first()?;
        Some(first.rsplit('/').next()?.to_lowercase())
    };
    let name = name.to_lowercase();
    // An app with fewer arguments is the main one, not one of its parts.
    apps.iter()
        .filter(|app| program(app).is_some_and(|program| program == name))
        .min_by_key(|app| app.command.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_scripts() {
        let name = |command: &str| script_name(command);
        assert_eq!(
            name("bash\0/usr/bin/rusty-desktop\0").as_deref(),
            Some("rusty-desktop")
        );
        assert!(is_desktop(
            &name("bash\0-e\0/usr/local/bin/rusty-desktop\0x").unwrap()
        ));
        assert_eq!(name("bash\0"), None);
        assert_eq!(name("bash\0-c\0/bin/a; b\0"), None);
    }

    #[test]
    fn names_with_brackets() {
        let stat = "7 (a (b) c) S 1 7 7 0 -1 4 1 1 0 0 30 12 0 0 20 0 1 0 555 1 1";
        let process = parse(stat, "RssAnon:\t 10 kB\nRssShmem:\t 2 kB\n").unwrap();
        assert_eq!(process.name, "a (b) c");
        assert_eq!((process.ticks, process.started), (42, 555));
        assert_eq!(process.memory, 12 * 1024);
        assert!(parse(stat, "").is_none());
        assert!(parse("", "").is_none());
    }

    #[test]
    fn ending_a_program() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let id = child.id() as i32;
        let mut tasks = Tasks::default();
        let task = |tasks: Vec<Task>| {
            let has = |task: &Task| task.processes.iter().any(|(other, _)| *other == id);
            tasks.into_iter().find(has).unwrap()
        };
        let mut found = task(tasks.read());
        assert!(found.own);
        found.processes.retain(|(other, _)| *other == id);
        // Another process has got the same number: it must not be touched.
        let mut other = found.clone();
        other.processes[0].1 += 1;
        end(&other, true).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        end(&found, false).unwrap();
        assert!(!child.wait().unwrap().success());
    }
}
