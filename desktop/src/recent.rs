// SPDX-License-Identifier: GPL-3.0-only

//! What was used last: files that apps have opened, and apps that were started
//! from the Start menu.

use std::{collections::HashMap, env, fs, time::SystemTime};

use chrono::DateTime;

use crate::{
    config,
    files::{Entry, state_folder, unescaped},
};

/// When apps were started, in seconds since 1970.
type Started = HashMap<String, i64>;

const FILE: &str = "started.json";

fn started() -> Started {
    let text = fs::read_to_string(state_folder().join(FILE)).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn remember_app(id: &str) {
    let mut started = started();
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    started.insert(id.into(), now.map_or(0, |now| now.as_secs() as i64));
    // The oldest ones are of no use anymore.
    while started.len() > 30 {
        let oldest = started.iter().min_by_key(|(_, time)| **time);
        let Some(id) = oldest.map(|(id, _)| id.clone()) else {
            break;
        };
        started.remove(&id);
    }
    let text = serde_json::to_string(&started).unwrap_or_default();
    if let Err(err) = config::write(&state_folder().join(FILE), &text) {
        eprintln!("Couldn't remember a started app: {err}");
    }
}

pub enum Recent {
    /// Its id.
    App(String),
    File(Entry),
}

/// The newest ones first. Files that are gone are left out.
pub fn list(most: usize) -> Vec<Recent> {
    let mut found: Vec<(i64, Result<String, String>)> = started()
        .into_iter()
        .map(|(id, time)| (time, Ok(id)))
        .collect();
    // GNOME's and KDE's file windows both write into this list.
    let folder = env::var_os("XDG_DATA_HOME").map(Into::into);
    let folder = folder.or_else(|| Some(env::home_dir()?.join(".local/share")));
    let text = fs::read_to_string(folder.unwrap_or_default().join("recently-used.xbel"));
    let files = read_files(&text.unwrap_or_default());
    found.extend(files.into_iter().map(|(time, path)| (time, Err(path))));
    found.sort_by_key(|(time, _)| -time);
    found
        .into_iter()
        .filter_map(|(_, what)| match what {
            Ok(id) => Some(Recent::App(id)),
            Err(path) => {
                let path = unescaped(&path);
                path.exists().then(|| Recent::File(Entry::new(path)))
            }
        })
        .take(most)
        .collect()
}

/// Every file has a line like
/// `<bookmark href="file:///home/me/a.txt" added="…" modified="2026-05-01T10:00:00Z" …>`.
fn read_files(text: &str) -> Vec<(i64, String)> {
    let value = |tag: &str, name: &str| {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        let end = tag[start..].find('"')?;
        Some(tag[start..start + end].to_string())
    };
    let tags = text.split("<bookmark ").skip(1);
    tags.filter_map(|tag| {
        let tag = format!(" {}", tag.split('>').next()?);
        let path = value(&tag, "href")?.strip_prefix("file://")?.to_string();
        let path = path.replace("&apos;", "'").replace("&amp;", "&");
        let time = value(&tag, "modified")?;
        let time = DateTime::parse_from_rfc3339(&time).ok()?;
        Some((time.timestamp(), path))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files() {
        let text = r#"<?xml version="1.0"?><xbel>
  <bookmark href="file:///a/b%20c.txt" added="2026-01-01T00:00:00Z" modified="1970-01-01T00:01:00Z" visited="x">
    <info/></bookmark>
  <bookmark href="https://a.b/" added="x" modified="1970-01-01T00:01:00Z"/>
  <bookmark href="file:///d&amp;e" added="x" modified="1970-01-01T00:00:05.123456Z"/>
</xbel>"#;
        let files = read_files(text);
        assert_eq!(files, [(60, "/a/b%20c.txt".into()), (5, "/d&e".into())]);
    }
}
