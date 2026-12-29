// SPDX-License-Identifier: GPL-3.0-only

//! Changes to the other battery of a laptop before the first one is empty, see
//! `batteries.rs`. Runs as a service of the system:
//!
//!   rusty-battery            watch the batteries
//!   rusty-battery status     what it sees and would do, changes nothing
//!   rusty-battery sleep      use the fullest battery, before going to sleep
//!   rusty-battery release    let the computer decide again
//!   rusty-battery test       try whether changing over works
//!   rusty-battery set <true|false> <percent> <true|false>
//!                            on, when to change over, shut down in an emergency

use std::{
    env,
    process::{Command, ExitCode},
    thread,
    time::Duration,
};

use desktop::batteries::{
    Decision, Pack, SUPPLIES, Settings, decide, fullest, is_stuck, packs, plugged_in,
};

/// How often it looks. Reading a few small files is almost nothing.
const PAUSE: Duration = Duration::from_secs(10);
/// How often in a row something has to be true before it is believed.
const PATIENCE: u32 = 3;
/// After a change that didn't work, this many looks until the next one.
const RETRY: u32 = 12;

/// Tests use a folder of their own, and never shut down.
fn supplies() -> String {
    env::var("RUSTY_BATTERY_TEST").unwrap_or(SUPPLIES.into())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        [] => watch(),
        ["status"] => {
            status();
            Ok(())
        }
        ["sleep"] => prepare_sleep(),
        ["release"] => release(&packs(supplies())),
        ["test"] => test(),
        ["set", on, percent, shut_down] => set(on, percent, shut_down),
        _ => Err("Unknown command, see the start of rusty-battery.rs".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

type Result<T = ()> = std::result::Result<T, String>;

fn use_only(packs: &[Pack], new: usize) -> Result {
    // First let go of the old one: only one at a time.
    for (index, pack) in packs.iter().enumerate() {
        if index != new && pack.chosen {
            choose(pack, false)?;
        }
    }
    choose(&packs[new], true)
}

fn choose(pack: &Pack, chosen: bool) -> Result {
    let result = pack.choose(chosen);
    result.map_err(|err| format!("Couldn't tell {} what to do: {err}", pack.name()))
}

fn release(packs: &[Pack]) -> Result {
    // Try all of them, even if one fails.
    let chosen = packs.iter().filter(|pack| pack.chosen);
    let results: Vec<Result> = chosen.map(|pack| choose(pack, false)).collect();
    results.into_iter().collect()
}

fn watch() -> Result {
    let mut stuck = 0;
    let mut wait = 0;
    let mut looks_since_change = None;
    loop {
        let settings = Settings::load();
        let packs = packs(supplies());
        if !settings.on || plugged_in(supplies()) {
            // While charging, a battery must not be told to empty itself.
            if let Err(err) = release(&packs) {
                eprintln!("{err}");
            }
            (stuck, wait, looks_since_change) = (0, 0, None);
            thread::sleep(PAUSE);
            continue;
        }

        // Did the last change work?
        if let Some((name, looks)) = looks_since_change.take() {
            let new = packs.iter().find(|pack| pack.name() == name);
            if new.is_some_and(|pack| pack.discharging) {
                println!("Now running on {name}");
            } else if looks < PATIENCE {
                looks_since_change = Some((name, looks + 1));
            } else {
                eprintln!("Changing to {name} didn't work, trying again later");
                if let Err(err) = release(&packs) {
                    eprintln!("{err}");
                }
                wait = RETRY;
            }
        }

        stuck = if is_stuck(&packs) { stuck + 1 } else { 0 };
        if stuck >= PATIENCE && settings.shut_down {
            eprintln!("The battery is almost empty and changing over doesn't work: shutting down");
            shut_down();
            stuck = 0;
        }
        // It is urgent, so don't wait for the next try.
        if stuck == 1 {
            wait = 0;
        }

        if wait > 0 {
            wait -= 1;
        } else if looks_since_change.is_none() {
            let result = match decide(&packs, settings.switch_at) {
                Decision::Stay => Ok(()),
                Decision::LetGo => release(&packs),
                Decision::Use(new) => {
                    let pack = &packs[new];
                    println!("Changing over to {} with {} %", pack.name(), pack.level);
                    looks_since_change = Some((pack.name(), 0));
                    use_only(&packs, new)
                }
            };
            if let Err(err) = result {
                eprintln!("{err}");
                looks_since_change = None;
                wait = RETRY;
            }
        }
        thread::sleep(PAUSE);
    }
}

fn shut_down() {
    if env::var_os("RUSTY_BATTERY_TEST").is_some() {
        return println!("(test: not really)");
    }
    if let Err(err) = Command::new("systemctl").arg("poweroff").status() {
        eprintln!("Couldn't shut down: {err}");
    }
}

fn status() {
    let settings = Settings::load();
    let packs = packs(supplies());
    println!("{settings:?}");
    println!("Plugged in: {}", plugged_in(supplies()));
    for pack in &packs {
        println!(
            "{}: {} %{}{}",
            pack.name(),
            pack.level,
            if pack.discharging { ", in use" } else { "" },
            if pack.chosen { ", chosen" } else { "" },
        );
    }
    println!("Decision: {:?}", decide(&packs, settings.switch_at));
}

fn prepare_sleep() -> Result {
    let packs = packs(supplies());
    if !Settings::load().on || plugged_in(supplies()) {
        return release(&packs);
    }
    match fullest(&packs) {
        // Otherwise the computer may take the other one again.
        Some(best) => use_only(&packs, best),
        None => Ok(()),
    }
}

/// Uses the battery that isn't in use for a moment.
fn test() -> Result {
    let before = packs(supplies());
    if plugged_in(supplies()) {
        return Err("Please unplug the computer first.".into());
    }
    if before.len() < 2 {
        return Err("This computer doesn't have two batteries that can be chosen.".into());
    }
    if let Some(low) = before.iter().find(|pack| pack.level < 15) {
        return Err(format!(
            "{} only has {} %. Please charge it first, otherwise the computer could turn off.",
            low.name(),
            low.level
        ));
    }
    let other = (before.iter().position(|pack| !pack.discharging))
        .ok_or("Both batteries are in use at the same time.")?;
    use_only(&before, other)?;
    let mut works = false;
    for _ in 0..20 {
        thread::sleep(Duration::from_secs(1));
        let now = packs(supplies());
        works = (now.iter()).any(|pack| pack.name() == before[other].name() && pack.discharging);
        if works {
            break;
        }
    }
    release(&packs(supplies()))?;
    match works {
        true => {
            println!("Changing over works.");
            Ok(())
        }
        false => Err("The computer kept using the same battery.".into()),
    }
}

fn set(on: &str, percent: &str, shut_down: &str) -> Result {
    let wrong = "Expected: true or false, a number, true or false";
    let settings = Settings {
        on: on.parse().map_err(|_| wrong)?,
        switch_at: percent.parse().map_err(|_| wrong)?,
        shut_down: shut_down.parse().map_err(|_| wrong)?,
    };
    let result = settings.checked().save();
    result.map_err(|err| format!("Couldn't save the settings: {err}"))
}
