// SPDX-License-Identifier: GPL-3.0-only

//! The people who can log in. Changes ask for an administrator's password.

use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

use crate::lang::t;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct User {
    /// What one logs in with.
    pub name: String,
    pub full_name: String,
    /// May change the computer.
    pub admin: bool,
    /// The one who is using the computer.
    pub me: bool,
}

/// Members of these groups can use `sudo`: Arch and Fedora, Debian and Ubuntu.
const ADMIN_GROUPS: [&str; 2] = ["wheel", "sudo"];

pub fn users() -> Vec<User> {
    let read = |file| fs::read_to_string(file).unwrap_or_default();
    let me = rustix::process::getuid().as_raw();
    parse(&read("/etc/passwd"), &read("/etc/group"), me)
}

fn parse(passwd: &str, group: &str, me: u32) -> Vec<User> {
    let admins: Vec<&str> = (group.lines())
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            ADMIN_GROUPS.contains(&name).then(|| fields.nth(2))?
        })
        .flat_map(|members| members.split(','))
        .collect();
    let mut users: Vec<User> = (passwd.lines())
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [name, _, id, _, full_name, ..] = fields[..] else {
                return None;
            };
            // The others belong to programs.
            let id: u32 = id.parse().ok()?;
            (1000..60000).contains(&id).then(|| User {
                name: name.into(),
                full_name: full_name.split(',').next().unwrap_or_default().into(),
                admin: admins.contains(&name),
                me: id == me,
            })
        })
        .collect();
    users.sort_by_key(|user| (!user.me, user.name.clone()));
    users
}

/// Suggests a name to log in with: "Jana Nováková" becomes "jana".
pub fn suggest(full_name: &str) -> String {
    let first = full_name.split_whitespace().next().unwrap_or_default();
    let plain = |char: char| match char {
        'á' | 'ä' => 'a',
        'č' => 'c',
        'ď' => 'd',
        'é' | 'ě' => 'e',
        'í' => 'i',
        'ľ' | 'ĺ' => 'l',
        'ň' => 'n',
        'ó' | 'ö' | 'ô' => 'o',
        'ř' => 'r',
        'š' => 's',
        'ť' => 't',
        'ú' | 'ů' | 'ü' => 'u',
        'ý' => 'y',
        'ž' => 'z',
        other => other,
    };
    (first.to_lowercase().chars().map(plain))
        .filter(char::is_ascii_alphanumeric)
        .take(32)
        .collect()
}

/// What is wrong with the data of a new user.
pub fn check(
    users: &[User],
    name: &str,
    full_name: &str,
    password: &str,
    again: &str,
) -> Option<&'static str> {
    let first = |char: char| char.is_ascii_lowercase() || char == '_';
    let other = |char: char| first(char) || char.is_ascii_digit() || char == '-';
    let good = name.starts_with(first) && name.chars().all(other) && name.len() <= 32;
    if !good {
        return Some(t(
            "The login name needs small letters a–z, digits, - or _, and starts with a letter.",
            "Přihlašovací jméno se skládá z malých písmen a–z, číslic, - nebo _ a začíná písmenem.",
        ));
    }
    if users.iter().any(|user| user.name == name) {
        return Some(t(
            "This user already exists.",
            "Tento uživatel už existuje.",
        ));
    }
    if full_name.contains([':', ',', '=', '"', '\\']) || full_name.contains(char::is_control) {
        return Some(t(
            "The name can't contain : , = \" or \\",
            "Jméno nesmí obsahovat : , = \" ani \\",
        ));
    }
    check_password(password, again)
}

pub fn check_password(password: &str, again: &str) -> Option<&'static str> {
    if password.is_empty() {
        return Some(t("Choose a password.", "Zvolte heslo."));
    }
    if password != again {
        return Some(t("The passwords are different.", "Hesla se liší."));
    }
    None
}

// The scripts get names as arguments and passwords as input, never as a part of
// the command: other users can see those.

/// Name, full name, and "admin" or nothing.
const CREATE: &str = r#"
useradd --create-home --comment "$2" -- "$1" || exit 1
if ! chpasswd; then
    userdel --remove -- "$1" 2>/dev/null
    exit 1
fi
if [ "$3" = admin ]; then
    getent group wheel >/dev/null && group=wheel || group=sudo
    gpasswd --add "$1" "$group" >/dev/null
fi
"#;

/// Name, and "--add" or "--delete".
const ADMIN: &str = r#"
getent group wheel >/dev/null && group=wheel || group=sudo
gpasswd "$2" "$1" "$group" >/dev/null
"#;

pub fn create(name: &str, full_name: &str, password: &str, admin: bool) -> Result<(), String> {
    let admin = if admin { "admin" } else { "" };
    root(CREATE, &[name, full_name, admin], &login(name, password))
}

pub fn set_password(name: &str, password: &str) -> Result<(), String> {
    root("chpasswd", &[], &login(name, password))
}

pub fn set_admin(name: &str, admin: bool) -> Result<(), String> {
    root(ADMIN, &[name, if admin { "--add" } else { "--delete" }], "")
}

/// Their files in /home stay.
pub fn remove(name: &str) -> Result<(), String> {
    root(r#"userdel -- "$1""#, &[name], "")
}

/// What `chpasswd` reads.
fn login(name: &str, password: &str) -> String {
    format!("{name}:{password}\n")
}

fn root(script: &str, arguments: &[&str], input: &str) -> Result<(), String> {
    as_administrator(script, arguments, input)
}

/// Runs a shell script as root. The computer asks for the password.
pub fn as_administrator(script: &str, arguments: &[&str], input: &str) -> Result<(), String> {
    let mut child = Command::new("pkexec")
        .args(["/bin/sh", "-c", script, "sh"])
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("pkexec: {err}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // Fails if the user closed the password window.
        let _ = stdin.write_all(input.as_bytes());
    }
    let output = child.wait_with_output().map_err(|err| err.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    // 126: closed the window, 127: not allowed.
    let text = String::from_utf8_lossy(&output.stderr);
    Err(match (output.status.code(), text.trim().lines().last()) {
        (Some(126), _) => t("Nothing was changed.", "Nic se nezměnilo.").into(),
        (Some(127), _) => t(
            "An administrator has to allow this.",
            "Tohle musí povolit správce.",
        )
        .into(),
        (_, Some(line)) => line.into(),
        _ => format!("{}", output.status),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finding_users() {
        let passwd = "root:x:0:0::/root:/bin/bash\njan:x:1000:1000:Jan Novák,,,:/home/jan:/bin/sh\n\
                      eva:x:1001:1001::/home/eva:/bin/sh\nnobody:x:65534:65534::/:/bin/false\n";
        let group = "wheel:x:998:petr,eva\nusers:x:100:jan\nsudo:x:27:\n";
        let users = parse(passwd, group, 1000);
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].full_name, "Jan Novák");
        assert!(users[0].me && !users[0].admin);
        assert!(!users[1].me && users[1].admin);
    }

    #[test]
    fn checking_users() {
        let users = parse("eva:x:1001:1001::/:/bin/sh", "", 0);
        let check = |name, full_name, password, again| {
            check(&users, name, full_name, password, again).is_none()
        };
        assert!(check("jan", "Jan Novák", "x y:z", "x y:z"));
        assert!(!check("jan", "Jan", "a", "b"));
        assert!(!check("jan", "Jan", "", ""));
        assert!(!check("jan", "a:b", "a", "a"));
        for name in ["", "Jan", "1jan", "-r", "jan;rm", "a b", "eva", "$(id)"] {
            assert!(!check(name, "", "a", "a"), "{name}");
        }
        assert_eq!(suggest("Jiří Dvořák"), "jiri");
        assert_eq!(suggest(""), "");
    }
}
