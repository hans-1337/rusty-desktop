// SPDX-License-Identifier: GPL-3.0-only

//! The parts of the desktop that can be replaced by other programs.
//!
//! To suggest another program in the Settings app, add a line to `known`. Any
//! other command can be typed in there as well.

use std::{env, os::unix::fs::PermissionsExt, os::unix::process::CommandExt, process::Command};

use crate::{
    apps::parse_command,
    config::{Choice, Config, Modules},
    lang::t,
    system::notifications,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Module {
    Taskbar,
    Start,
    Notifications,
    Wallpaper,
    Terminal,
    Files,
    Lock,
    Screenshot,
    /// The window that asks for the administrator's password.
    Passwords,
}

/// A program that we know how to start.
pub struct Known {
    pub name: &'static str,
    pub command: &'static str,
    /// Other programs in its command.
    needs: &'static [&'static str],
}

const fn known(name: &'static str, command: &'static str) -> Known {
    Known {
        name,
        command,
        needs: &[],
    }
}

impl Known {
    pub fn is_installed(&self) -> bool {
        installed(self.command) && self.needs.iter().all(|program| installed(program))
    }
}

impl Module {
    pub const ALL: [Module; 9] = [
        Module::Taskbar,
        Module::Start,
        Module::Notifications,
        Module::Wallpaper,
        Module::Terminal,
        Module::Files,
        Module::Lock,
        Module::Screenshot,
        Module::Passwords,
    ];

    /// The programs for it. Without a built-in one, the first that is installed
    /// is used.
    pub fn known(self) -> &'static [Known] {
        match self {
            Module::Taskbar => {
                const {
                    &[
                        known("Waybar", "waybar"),
                        known("Ironbar", "ironbar"),
                        known("sfwbar", "sfwbar"),
                        known("nwg-panel", "nwg-panel"),
                    ]
                }
            }
            Module::Start => {
                const {
                    &[
                        known("Fuzzel", "fuzzel"),
                        known("Wofi", "wofi --show drun"),
                        known("Rofi", "rofi -show drun"),
                        known("Tofi", "tofi-drun --drun-launch=true"),
                        known("nwg-drawer", "nwg-drawer"),
                    ]
                }
            }
            Module::Notifications => {
                const {
                    &[
                        known("Mako", "mako"),
                        known("Dunst", "dunst"),
                        known("SwayNotificationCenter", "swaync"),
                        known("Fnott", "fnott"),
                    ]
                }
            }
            Module::Wallpaper => {
                const {
                    &[
                        known("swaybg", "swaybg -m fill -i \"$WALLPAPER\""),
                        known("hyprpaper", "hyprpaper"),
                        known("wpaperd", "wpaperd"),
                        known("awww", "awww-daemon"),
                    ]
                }
            }
            Module::Terminal => {
                const {
                    &[
                        known("rex", "rex"),
                        known("kitty", "kitty"),
                        known("foot", "foot"),
                        known("Alacritty", "alacritty"),
                        known("Ghostty", "ghostty"),
                        known("WezTerm", "wezterm"),
                        known("Konsole", "konsole"),
                        known("GNOME Terminal", "gnome-terminal"),
                        known("xterm", "xterm"),
                    ]
                }
            }
            Module::Files => {
                const {
                    &[
                        known("rexplorer", "rexplorer"),
                        known("Dolphin", "dolphin"),
                        known("Nautilus", "nautilus"),
                        known("Thunar", "thunar"),
                        known("Nemo", "nemo"),
                        known("PCManFM-Qt", "pcmanfm-qt"),
                        known("PCManFM", "pcmanfm"),
                        known("COSMIC Files", "cosmic-files"),
                    ]
                }
            }
            Module::Lock => {
                const {
                    &[
                        known("Rusty Lock", RUSTY_LOCK),
                        known("swaylock", "swaylock"),
                        known("hyprlock", "hyprlock"),
                        known("gtklock", "gtklock"),
                        known("waylock", "waylock"),
                    ]
                }
            }
            Module::Screenshot => {
                const {
                    &[
                        Known {
                            name: "grim + slurp",
                            command: "grim -g \"$(slurp)\" - | wl-copy",
                            needs: &["slurp", "wl-copy"],
                        },
                        known("Flameshot", "flameshot gui"),
                    ]
                }
            }
            Module::Passwords => {
                const {
                    &[
                        known(
                            "hyprpolkitagent",
                            "/usr/lib/hyprpolkitagent/hyprpolkitagent",
                        ),
                        known(
                            "polkit-gnome",
                            "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
                        ),
                        known(
                            "mate-polkit",
                            "/usr/lib/mate-polkit/polkit-mate-authentication-agent-1",
                        ),
                        known("lxqt-policykit", "lxqt-policykit-agent"),
                        known(
                            "polkit-kde-agent",
                            "/usr/lib/polkit-kde-authentication-agent-1",
                        ),
                    ]
                }
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Module::Taskbar => t("Taskbar", "Hlavní panel"),
            Module::Start => t("Start menu", "Nabídka Start"),
            Module::Notifications => t("Notifications", "Oznámení"),
            Module::Wallpaper => t("Wallpaper", "Tapeta"),
            Module::Terminal => t("Terminal", "Terminál"),
            Module::Files => t("File manager", "Správce souborů"),
            Module::Lock => t("Lock screen", "Zamykání obrazovky"),
            Module::Screenshot => t("Screenshots", "Snímky obrazovky"),
            Module::Passwords => t("Administrator password", "Heslo správce"),
        }
    }

    /// The desktop can do it without another program.
    pub fn is_built_in(self) -> bool {
        matches!(
            self,
            Module::Taskbar
                | Module::Start
                | Module::Notifications
                | Module::Wallpaper
                | Module::Screenshot
        )
    }

    pub fn choice(self, modules: &Modules) -> &Choice {
        match self {
            Module::Taskbar => &modules.taskbar,
            Module::Start => &modules.start,
            Module::Notifications => &modules.notifications,
            Module::Wallpaper => &modules.wallpaper,
            Module::Terminal => &modules.terminal,
            Module::Files => &modules.files,
            Module::Lock => &modules.lock,
            Module::Screenshot => &modules.screenshot,
            Module::Passwords => &modules.passwords,
        }
    }

    pub fn choice_mut(self, modules: &mut Modules) -> &mut Choice {
        match self {
            Module::Taskbar => &mut modules.taskbar,
            Module::Start => &mut modules.start,
            Module::Notifications => &mut modules.notifications,
            Module::Wallpaper => &mut modules.wallpaper,
            Module::Terminal => &mut modules.terminal,
            Module::Files => &mut modules.files,
            Module::Lock => &mut modules.lock,
            Module::Screenshot => &mut modules.screenshot,
            Module::Passwords => &mut modules.passwords,
        }
    }

    /// The command to run. `None` if it is off, built in, or if there is no
    /// program for it.
    pub fn command(self, modules: &Modules) -> Option<String> {
        match self.choice(modules) {
            Choice::Off => None,
            Choice::Run(command) => Some(command.clone()),
            Choice::Default if self.is_built_in() => None,
            Choice::Default => {
                let found = self.known().iter().find(|known| known.is_installed());
                found.map(|known| known.command.into())
            }
        }
    }
}

/// Our own lock screen. It has its own repository: hans-1337/rusty-lock
pub const RUSTY_LOCK: &str = "rusty-lock";

/// Whether the program at the start of a command exists.
pub fn installed(command: &str) -> bool {
    let Some(program) = command.split_whitespace().next() else {
        return false;
    };
    // Something for the shell, such as "NAME=value program". It will find out.
    if program.contains(['=', '$', '(', '"', '\'', '~', ';', '&', '|']) {
        return true;
    }
    let runs = |path: std::path::PathBuf| {
        path.metadata()
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        return runs(program.into());
    }
    let paths = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&paths).any(|folder| runs(folder.join(program)))
}

/// What has to stand before a command, so that it runs in the terminal.
pub fn in_terminal() -> Vec<String> {
    let config = Config::read().ok().flatten().unwrap_or_default();
    let terminal = Module::Terminal.command(&config.modules);
    before_command(terminal.as_deref().unwrap_or("xterm"))
}

fn before_command(terminal: &str) -> Vec<String> {
    let mut parts = parse_command(terminal);
    let program = parts.first().map(String::as_str).unwrap_or_default();
    let more: &[&str] = match program.rsplit('/').next().unwrap_or_default() {
        "kitty" | "foot" | "footclient" => &[],
        "wezterm" => &["start", "--"],
        "gnome-terminal" | "ptyxis" => &["--"],
        "xfce4-terminal" => &["-x"],
        _ => &["-e"],
    };
    parts.extend(more.iter().map(|part| part.to_string()));
    parts
}

/// Becomes the program for a module. For the commands `taskbar terminal`,
/// `taskbar files`, `taskbar lock` and `taskbar screenshot`.
pub fn become_program(module: Module) -> anyhow::Error {
    let config = Config::load();
    crate::lang::set(config.language);
    let Some(command) = module.command(&config.modules) else {
        let names: Vec<_> = module.known().iter().map(|known| known.name).collect();
        let text = format!(
            "{} {}",
            t(
                "No program for this is installed. These work:",
                "Není na to nainstalovaný žádný program. Fungují tyto:"
            ),
            names.join(", ")
        );
        if *module.choice(&config.modules) == Choice::Default {
            let _ = notifications::send(module.name(), &text);
        }
        return anyhow::anyhow!(text);
    };
    let mut shell = Command::new("sh");
    if let Some(home) = env::home_dir().filter(|home| home.is_dir()) {
        shell.current_dir(home);
    }
    // Only returns if that didn't work.
    shell.args(["-c", &command]).exec().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_programs() {
        let mut modules = Modules::default();
        assert_eq!(Module::Taskbar.command(&modules), None);
        modules.taskbar = Choice::Run("waybar -c x".into());
        assert_eq!(
            Module::Taskbar.command(&modules).as_deref(),
            Some("waybar -c x")
        );
        modules.terminal = Choice::Off;
        assert_eq!(Module::Terminal.command(&modules), None);
        for module in Module::ALL {
            assert_eq!(*module.choice(&Modules::default()), Choice::Default);
            *module.choice_mut(&mut modules) = Choice::Off;
            assert_eq!(*module.choice(&modules), Choice::Off);
        }
    }

    #[test]
    fn finding_programs() {
        assert!(installed("sh -c true"));
        assert!(installed("/bin/sh"));
        assert!(installed("NAME=1 something"));
        assert!(!installed("/etc/passwd"));
        assert!(!installed("surely-not-installed --now"));
        assert!(!installed(""));
    }

    #[test]
    fn commands_in_terminals() {
        assert_eq!(before_command("kitty --single"), ["kitty", "--single"]);
        assert_eq!(
            before_command("/usr/bin/alacritty"),
            ["/usr/bin/alacritty", "-e"]
        );
        assert_eq!(before_command("wezterm"), ["wezterm", "start", "--"]);
    }
}
