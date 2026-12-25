// SPDX-License-Identifier: GPL-3.0-only

//! Runs the programs that the user chose instead of parts of this desktop, and
//! the ones that should start with it.

use std::{
    collections::HashMap,
    env,
    os::unix::process::{CommandExt, ExitStatusExt},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use desktop::{
    canvas::Rect,
    config::Choice,
    lang::t,
    modules::{Module, installed},
};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::{Taskbar, popups::Popup};

/// A program that ends sooner doesn't work, so it isn't started again.
const TOO_SOON: Duration = Duration::from_secs(5);

/// Something that should run.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Job {
    /// `None` for the ones that only start with the desktop.
    module: Option<Module>,
    command: String,
    /// The wallpaper, if the command wants to know it.
    picture: Option<String>,
}

struct Program {
    job: Job,
    pid: Pid,
    /// After that, the number may belong to another program.
    ended: Arc<Mutex<bool>>,
    since: Instant,
    stopping: bool,
}

/// Why a program isn't started again.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// It did what it should.
    Done,
    Failed,
}

pub struct Ended(Pid, Option<ExitStatus>);

pub struct Programs {
    running: Vec<Program>,
    over: HashMap<Job, End>,
    sender: Sender<Ended>,
    /// What we did ourselves when we looked the last time.
    built_in: Option<[bool; 3]>,
}

impl Programs {
    pub fn new(sender: Sender<Ended>) -> Self {
        Programs {
            running: Vec::new(),
            over: HashMap::new(),
            sender,
            built_in: None,
        }
    }

    /// With a changed setting, everything gets another chance.
    pub fn try_again(&mut self) {
        self.over.clear();
    }

    fn start(&mut self, job: Job) -> std::io::Result<()> {
        // `setpriv` ends the program when the taskbar ends, no matter how.
        let mut command = Command::new("setpriv");
        command
            .args(["--pdeathsig", "TERM", "sh", "-c", &job.command])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // So that everything the command starts can be stopped together.
            .process_group(0);
        if let Some(picture) = &job.picture {
            command.env("WALLPAPER", picture);
        }
        if let Some(home) = env::home_dir().filter(|home| home.is_dir()) {
            command.current_dir(home);
        }
        let mut child = command.spawn()?;
        let pid = Pid::from_child(&child);
        let ended = Arc::new(Mutex::new(false));
        let (sender, over) = (self.sender.clone(), ended.clone());
        thread::spawn(move || {
            // Only waits. The number stays taken until `child.wait`.
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
            let _ = waitid(WaitId::Pid(pid), options);
            let mut over = over.lock().unwrap();
            let status = child.wait().ok();
            *over = true;
            let _ = sender.send(Ended(pid, status));
        });
        self.running.push(Program {
            job,
            pid,
            ended,
            since: Instant::now(),
            stopping: false,
        });
        Ok(())
    }

    pub fn stop_all(&mut self) {
        self.running.iter_mut().for_each(Program::stop);
    }
}

impl Program {
    fn stop(&mut self) {
        let ended = self.ended.lock().unwrap();
        if !*ended && !self.stopping {
            let _ = kill_process_group(self.pid, Signal::TERM);
        }
        self.stopping = true;
    }
}

impl Taskbar {
    /// Whether this program does it itself.
    pub fn is_built_in(&self, module: Module) -> bool {
        match module.choice(&self.config.modules) {
            Choice::Default => module.is_built_in(),
            Choice::Off => false,
            // Better than nothing.
            Choice::Run(command) => {
                self.programs.over.get(&self.job(module, command)) == Some(&End::Failed)
            }
        }
    }

    fn job(&self, module: Module, command: &str) -> Job {
        let picture = (module == Module::Wallpaper && command.contains("WALLPAPER")).then(|| {
            let file = &self.config.look.wallpaper;
            // It can also be a color.
            let is_file = Path::new(file).is_file();
            if is_file { file.clone() } else { String::new() }
        });
        Job {
            module: Some(module),
            command: command.into(),
            picture,
        }
    }

    /// Starts and stops programs, until the right ones run.
    pub fn update_programs(&mut self) {
        let modules = &self.config.modules;
        let mut wanted: Vec<Job> = [
            Module::Taskbar,
            Module::Notifications,
            Module::Wallpaper,
            Module::Passwords,
        ]
        .into_iter()
        // The desktop around a test window has one already.
        .filter(|module| *module != Module::Passwords || env::var_os("DESKTOP_TEST").is_none())
        .filter_map(|module| Some(self.job(module, &module.command(modules)?)))
        .collect();
        for command in &modules.also_start {
            let job = Job {
                module: None,
                command: command.clone(),
                picture: None,
            };
            if !command.trim().is_empty() && !wanted.contains(&job) {
                wanted.push(job);
            }
        }
        for program in &mut self.programs.running {
            let once = program.job.module == Some(Module::Start);
            if !once && !wanted.contains(&program.job) {
                program.stop();
            }
        }

        // Before others start: two of a kind would get in each other's way.
        self.update_built_in();
        let mut failed = Vec::new();
        for job in wanted {
            let same = |other: &Job| match job.module {
                Some(module) => other.module == Some(module),
                None => *other == job,
            };
            // If another one still has to stop, we come back when it did.
            let busy = (self.programs.running.iter()).any(|program| same(&program.job));
            if busy || self.programs.over.contains_key(&job) {
                continue;
            }
            if !installed(&job.command) || self.programs.start(job.clone()).is_err() {
                failed.push(job);
            }
        }
        for job in failed {
            self.program_failed(job);
        }
    }

    pub fn program_ended(&mut self, Ended(pid, status): Ended) {
        let running = &mut self.programs.running;
        let Some(index) = running.iter().position(|program| program.pid == pid) else {
            return;
        };
        let program = running.remove(index);
        let worked = status.is_some_and(|status| status.success());
        let job = program.job;
        if program.stopping {
            // The next one can start now.
            self.update_programs();
        } else if job.module == Some(Module::Start) {
            // Most of them report an error if nothing was chosen. The shell
            // uses these two if it couldn't start the program.
            if matches!(status.and_then(|status| status.code()), Some(126 | 127)) {
                self.program_failed(job);
            }
        } else if worked && (job.module.is_none() || program.since.elapsed() < TOO_SOON) {
            self.programs.over.insert(job, End::Done);
        } else if program.since.elapsed() < TOO_SOON {
            let reason = match status.and_then(|status| status.signal()) {
                Some(signal) => format!("signal {signal}"),
                None => format!("{:?}", status.and_then(|status| status.code())),
            };
            eprintln!("\"{}\" stopped right away ({reason})", job.command);
            self.program_failed(job);
        } else {
            self.update_programs();
        }
    }

    fn program_failed(&mut self, job: Job) {
        let program = job.command.split_whitespace().next().unwrap_or_default();
        let mut text = match installed(&job.command) {
            true => format!("{program} {}", t("doesn't work here.", "tu nefunguje.")),
            false => format!("{program} {}", t("isn't installed.", "není nainstalovaný.")),
        };
        if job.module.is_some_and(Module::is_built_in) {
            text += t(
                " The built-in one is back for now.",
                " Zatím je zpátky vestavěná verze.",
            );
        }
        let title = match job.module {
            Some(module) => module.name(),
            None => t("Start with the desktop", "Spouštět s prostředím"),
        };
        self.programs.over.insert(job, End::Failed);
        self.update_built_in();
        thread::spawn(move || {
            // Whoever shows the notifications may just be starting.
            thread::sleep(Duration::from_millis(1500));
            if let Err(err) = desktop::system::notifications::send(title, &text) {
                eprintln!("{title}: {text} ({err})");
            }
        });
    }

    /// Shows or hides our own parts.
    fn update_built_in(&mut self) {
        let now = [Module::Taskbar, Module::Notifications, Module::Wallpaper]
            .map(|module| self.is_built_in(module));
        let old = self.programs.built_in.replace(now);
        if old == Some(now) {
            return;
        }
        let [bar, notifications, wallpaper] = now;
        if old.is_none_or(|old| old[0] != bar) {
            self.move_bars();
        }
        if old.is_none_or(|old| old[1] != notifications) {
            self.system.receive_notifications(notifications);
        }
        if !wallpaper {
            self.wallpapers.clear();
        } else if self.wallpapers.is_empty() {
            let screens: Vec<_> = self.bars.iter().map(|bar| bar.output.clone()).collect();
            for screen in screens {
                self.add_wallpaper(screen);
            }
        }
        self.redraw_all();
    }

    /// Opens the Start menu or the program that replaces it. Closes it if it is
    /// open already.
    pub fn toggle_start(&mut self, bar: usize, area: Rect) {
        if let Choice::Run(command) = &self.config.modules.start
            && !self.is_built_in(Module::Start)
        {
            let job = self.job(Module::Start, command);
            self.close_popup();
            let mut running = self.programs.running.iter_mut();
            if let Some(open) = running.find(|program| program.job.module == job.module) {
                return open.stop();
            }
            if installed(&job.command) && self.programs.start(job.clone()).is_ok() {
                return;
            }
            self.program_failed(job);
        }
        if self.is_built_in(Module::Start) {
            // It may be hidden at the edge of the screen.
            self.unhide(bar);
            self.toggle(Popup::Start, bar, area);
        }
    }
}
