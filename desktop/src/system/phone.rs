// SPDX-License-Identifier: GPL-3.0-only

//! Files between a phone and this computer, without an app: the phone opens a
//! small web page that comes from here.
//!
//! What keeps others out: it only runs while its page in the Settings app is
//! open, it only answers in the network that the computer is in, and every
//! address needs a long random secret that is only in the QR code. There is one
//! folder for everything, and nothing outside of it can be read or written.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::hotspot::random;
use crate::{files::file_name, lang::t};

/// More than any request of the page needs.
const LONGEST_REQUEST: u64 = 16 * 1024;
const MOST_CONNECTIONS: usize = 16;
const PATIENCE: Duration = Duration::from_secs(20);
/// This stays free on the disk.
const SPARE: u64 = 500_000_000;

pub struct Server {
    /// For the QR code.
    pub address: String,
    pub folder: PathBuf,
    place: SocketAddr,
    shared: Arc<Shared>,
}

/// A file came from the phone.
pub type Arrived = Box<dyn Fn(String) + Send + Sync>;

struct Shared {
    secret: String,
    folder: PathBuf,
    arrived: Arrived,
    /// Phones that are connected now.
    streams: Mutex<HashMap<u64, TcpStream>>,
    /// What will still arrive, in bytes.
    expected: AtomicU64,
    stopped: AtomicBool,
}

/// Every read has to be done until then. Otherwise, somebody could keep all
/// places busy with one letter now and then.
struct InTime {
    stream: TcpStream,
    until: Option<Instant>,
}

impl Read for InTime {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some(until) = self.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.stream.set_read_timeout(Some(left))?;
        }
        self.stream.read(buffer)
    }
}

pub fn folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| "/tmp".into());
    home.join(t("Phone", "Telefon"))
}

/// The address of this computer in its network. Nothing is sent for that.
fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // An address that is only for examples. The kernel says how to get there.
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}

impl Server {
    pub fn start(arrived: Arrived) -> Result<Server, String> {
        let address = own_address().ok_or(t(
            "This computer isn't in a network",
            "Tento počítač není v žádné síti",
        ))?;
        Self::start_at(address, folder(), arrived).map_err(|err| err.to_string())
    }

    fn start_at(address: IpAddr, folder: PathBuf, arrived: Arrived) -> io::Result<Server> {
        fs::create_dir_all(&folder)?;
        clean_up(&folder);
        let secret: String = random::<16>()?
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let listener = TcpListener::bind((address, 0))?;
        let place = listener.local_addr()?;
        let shared = Arc::new(Shared {
            secret: secret.clone(),
            folder: folder.clone(),
            arrived,
            streams: Mutex::default(),
            expected: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
        });
        let own = shared.clone();
        thread::spawn(move || {
            for (number, stream) in (0..).zip(listener.incoming()) {
                if shared.stopped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(stream) = stream else {
                    // Too many open files, for example. That gets better.
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                if !shared.remember(number, &stream) {
                    continue;
                }
                let shared = shared.clone();
                thread::spawn(move || {
                    // The phone went away, that is normal.
                    let _ = shared.answer(stream);
                    shared.streams().remove(&number);
                });
            }
        });
        Ok(Server {
            address: format!("http://{place}/{secret}/"),
            folder,
            place,
            shared: own,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        // Also what is on its way right now.
        for stream in self.shared.streams().values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        // It waits for the next connection, so here is one.
        let _ = TcpStream::connect_timeout(&self.place, Duration::from_millis(500));
    }
}

struct Request {
    method: String,
    path: String,
    length: Option<u64>,
}

fn read_request(reader: &mut impl BufRead) -> io::Result<Option<Request>> {
    let mut head = reader.take(LONGEST_REQUEST);
    let mut line = String::new();
    head.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else {
        return Ok(None);
    };
    let (method, path) = (method.to_string(), path.to_string());
    let mut length = None;
    loop {
        line.clear();
        if head.read_line(&mut line)? == 0 {
            // It ended too early, or it is too long.
            return Ok(None);
        }
        if line.trim().is_empty() {
            return Ok(Some(Request {
                method,
                path,
                length,
            }));
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().ok();
        }
    }
}

/// Takes the same time for every wrong secret.
fn same(a: &str, b: &str) -> bool {
    let different = a
        .bytes()
        .zip(b.bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && different == 0
}

/// Files that didn't arrive, because the computer was turned off for example.
fn clean_up(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let number = name
            .strip_prefix('.')
            .and_then(|name| name.strip_suffix(".part"));
        let is_ours = number.is_some_and(|number| {
            number.len() == 16 && number.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        if is_ours && let Err(err) = fs::remove_file(entry.path()) {
            eprintln!("Couldn't clean up {name}: {err}");
        }
    }
}

impl Shared {
    fn streams(&self) -> MutexGuard<'_, HashMap<u64, TcpStream>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `false` if there are too many, or if the page was closed.
    fn remember(&self, number: u64, stream: &TcpStream) -> bool {
        let mut streams = self.streams();
        if streams.len() >= MOST_CONNECTIONS || self.stopped.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(stream) = stream.try_clone() else {
            return false;
        };
        streams.insert(number, stream);
        true
    }

    fn answer(&self, mut stream: TcpStream) -> io::Result<()> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut reader = BufReader::new(InTime {
            stream: stream.try_clone()?,
            until: Some(Instant::now() + PATIENCE),
        });
        let Some(request) = read_request(&mut reader)? else {
            return reply(&mut stream, "400 Bad Request", "text/plain", "", b"");
        };
        // A large file may take longer, as long as something arrives.
        reader.get_mut().until = None;
        stream.set_read_timeout(Some(PATIENCE))?;
        let path = request.path.trim_start_matches('/');
        let (secret, rest) = path.split_once('/').unwrap_or((path, ""));
        if !same(secret, &self.secret) {
            return reply(&mut stream, "404 Not Found", "text/plain", "", b"");
        }
        match (request.method.as_str(), rest) {
            ("GET", "") => {
                let page = page(&self.files());
                reply(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    "",
                    page.as_bytes(),
                )
            }
            ("GET", name) => self.send(&mut stream, &decoded(name)),
            ("PUT", name) => {
                let result = self.receive(&mut reader, &decoded(name), request.length);
                let status = match &result {
                    Ok(name) => {
                        (self.arrived)(name.clone());
                        "201 Created"
                    }
                    Err(err) if err.kind() == io::ErrorKind::StorageFull => {
                        "507 Insufficient Storage"
                    }
                    Err(_) => "400 Bad Request",
                };
                reply(&mut stream, status, "text/plain", "", b"")
            }
            _ => reply(&mut stream, "405 Method Not Allowed", "text/plain", "", b""),
        }
    }

    /// Only real files right in the folder: no links, nothing hidden.
    fn files(&self) -> Vec<(String, u64)> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let mut files: Vec<(String, u64)> = entries
            .filter_map(|entry| {
                let data = entry.path().symlink_metadata().ok()?;
                let name = entry.file_name().into_string().ok()?;
                (data.is_file() && !name.starts_with('.')).then_some((name, data.len()))
            })
            .collect();
        files.sort();
        files
    }

    fn send(&self, stream: &mut TcpStream, name: &str) -> io::Result<()> {
        // It has to be one from the list, so a path can't lead anywhere else.
        let known = self.files().into_iter().any(|(other, _)| other == name);
        let file = known.then(|| {
            OpenOptions::new()
                .read(true)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
                .open(self.folder.join(name))
        });
        let Some(Ok(mut file)) = file else {
            return reply(stream, "404 Not Found", "text/plain", "", b"");
        };
        let length = file.metadata()?.len();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
             Content-Length: {length}\r\nContent-Disposition: attachment; filename*=UTF-8''{}\r\n\
             {SAFETY}\r\n",
            encoded(name)
        )?;
        io::copy(&mut Read::by_ref(&mut file).take(length), stream)?;
        stream.flush()
    }

    fn receive(
        &self,
        reader: &mut impl Read,
        name: &str,
        length: Option<u64>,
    ) -> io::Result<String> {
        let length = length.ok_or(io::ErrorKind::InvalidInput)?;
        let name = safe_name(name).ok_or(io::ErrorKind::InvalidInput)?;
        let disk = rustix::fs::statvfs(&self.folder)?;
        let free = disk.f_bavail * disk.f_frsize;
        // Several files can arrive at the same time.
        let fits = |others: u64| {
            let all = others.checked_add(length)?;
            (all.saturating_add(SPARE) <= free).then_some(all)
        };
        let order = Ordering::SeqCst;
        if self.expected.fetch_update(order, order, fits).is_err() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let result = self.store(reader, &name, length);
        self.expected.fetch_sub(length, order);
        result
    }

    fn store(&self, reader: &mut impl Read, name: &str, length: u64) -> io::Result<String> {
        // Hidden until all of it is there.
        let number = random::<8>()?.map(|byte| format!("{byte:02x}")).concat();
        let waiting = self.folder.join(format!(".{number}.part"));
        let result = write_all_of(reader, &waiting, length, &self.stopped)
            .and_then(|()| place(&waiting, &self.folder, name));
        if result.is_err() {
            let _ = fs::remove_file(&waiting);
        }
        result
    }
}

fn write_all_of(
    reader: &mut impl Read,
    path: &Path,
    length: u64,
    stopped: &AtomicBool,
) -> io::Result<()> {
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    let mut left = length;
    while left > 0 {
        if stopped.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let most = buffer.len().min(left.try_into().unwrap_or(usize::MAX));
        let count = reader.read(&mut buffer[..most])?;
        if count == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        file.write_all(&buffer[..count])?;
        left -= count as u64;
    }
    file.sync_all()
}

/// Gives it its name. A file that is there already stays, the new one becomes
/// "photo (2).jpg".
fn place(waiting: &Path, folder: &Path, name: &str) -> io::Result<String> {
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path
        .extension()
        .map(|end| format!(".{}", end.to_string_lossy()));
    let end = end.unwrap_or_default();
    for number in 1..10_000 {
        let name = match number {
            1 => name.to_string(),
            _ => format!("{stem} ({number}){end}"),
        };
        // Unlike `rename`, this never replaces anything.
        match fs::hard_link(waiting, folder.join(&name)) {
            Ok(()) => {
                fs::remove_file(waiting)?;
                return Ok(name);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// A plain name for a file, or `None` if nothing is left of it.
fn safe_name(name: &str) -> Option<String> {
    let last = file_name(Path::new(name.trim()));
    let fine = |char: &char| !char.is_control() && !"/\\".contains(*char);
    let name: String = last.chars().filter(fine).collect();
    let name = name.trim_start_matches(['.', '-', ' ']).trim_end();
    // Linux counts bytes, and there should be room for " (2)".
    let mut end = name.len().min(200);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    // A program must not start with a click.
    let name = &name[..end];
    match name.to_lowercase().ends_with(".desktop") {
        true => Some(format!("{name}.txt")),
        false => (!name.is_empty()).then(|| name.into()),
    }
}

/// The browser asks for nothing from anywhere else, and keeps nothing.
const SAFETY: &str = "Connection: close\r\nCache-Control: no-store\r\n\
     Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
     X-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'; \
     style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; \
     base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n";

fn reply(
    stream: &mut TcpStream,
    status: &str,
    kind: &str,
    more: &str,
    body: &[u8],
) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{more}{SAFETY}\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn encoded(text: &str) -> String {
    let byte = |byte: u8| match byte {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (byte as char).to_string(),
        _ => format!("%{byte:02X}"),
    };
    text.bytes().map(byte).collect()
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let digits = bytes.get(index + 1..index + 3);
        let number = digits
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        match (bytes[index], number) {
            (b'%', Some(number)) => {
                result.push(number);
                index += 3;
            }
            (byte, _) => {
                result.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&result).into_owned()
}

fn for_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn page(files: &[(String, u64)]) -> String {
    let lines: String = (files.iter())
        .map(|(name, size)| {
            format!(
                "<a class=file href=\"{}\"><b>{}</b><i>{}</i></a>",
                encoded(name),
                for_html(name),
                super::hardware::size(*size as f32)
            )
        })
        .collect();
    let lines = match files.is_empty() {
        true => format!(
            "<p class=dim>{}</p>",
            t(
                "Nothing yet. Files from the folder “Phone” on the computer show up here.",
                "Zatím nic. Tady se objeví soubory ze složky „Telefon“ v počítači."
            )
        ),
        false => lines,
    };
    include_str!("phone.html")
        .replace("{title}", &for_html(&computer()))
        .replace(
            "{send}",
            t("Send files to the computer", "Poslat soubory do počítače"),
        )
        .replace("{get}", t("On the computer", "V počítači"))
        .replace("{done}", t("Sent", "Odesláno"))
        .replace("{failed}", t("That didn't work", "To se nepovedlo"))
        .replace("{full}", t("The disk is full", "Disk je plný"))
        // Last, so that the name of a file can't have any of the others in it.
        .replace("{files}", &lines)
}

fn computer() -> String {
    let name = fs::read_to_string("/etc/hostname").unwrap_or_default();
    match name.trim() {
        "" => "Rusty Desktop".into(),
        name => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn ask(server: &Server, request: &str, body: &[u8]) -> String {
        let mut stream = TcpStream::connect(server.place).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        // It may have hung up already.
        let _ = stream.write_all(body);
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).into_owned()
    }

    #[test]
    fn files_in_both_directions() {
        let folder = std::env::temp_dir().join(format!("phone-{}", std::process::id()));
        fs::create_dir_all(folder.join("share")).unwrap();
        let share = folder.join("share");
        fs::write(folder.join("secret.txt"), "private").unwrap();
        fs::write(share.join("a <b>.txt"), "hello").unwrap();
        // Of an earlier time.
        fs::write(share.join(".0123456789abcdef.part"), "half").unwrap();
        std::os::unix::fs::symlink("../secret.txt", share.join("link.txt")).unwrap();
        let (sender, arrived) = mpsc::channel();
        let arrived_too = Box::new(move |name| sender.send(name).unwrap());
        let local = [127, 0, 0, 1].into();
        let server = Server::start_at(local, share.clone(), arrived_too).unwrap();
        let secret = server.address.split('/').nth(3).unwrap().to_string();
        assert_eq!(secret.len(), 32);
        let get = |path: &str| ask(&server, &format!("GET {path} HTTP/1.1\r\n\r\n"), b"");

        // Without the secret there is nothing to see.
        for path in ["/", "/x/", "/favicon.ico", &format!("/{}/", &secret[..31])] {
            assert!(get(path).starts_with("HTTP/1.1 404"), "{path}");
        }
        let page = get(&format!("/{secret}/"));
        assert!(page.contains("a &lt;b&gt;.txt") && !page.contains("link.txt"));
        assert!(get(&format!("/{secret}/a%20%3Cb%3E.txt")).ends_with("\r\n\r\nhello"));
        for path in [
            "../secret.txt",
            "..%2Fsecret.txt",
            "link.txt",
            "%2Fetc%2Fpasswd",
        ] {
            assert!(
                get(&format!("/{secret}/{path}")).starts_with("HTTP/1.1 404"),
                "{path}"
            );
        }

        let put = |name: &str, length: &str, body: &[u8]| {
            let head = format!("PUT /{secret}/{name} HTTP/1.1\r\nContent-Length: {length}\r\n\r\n");
            ask(&server, &head, body)
        };
        assert!(put("..%2F..%2Fphoto.jpg", "3", b"abc").starts_with("HTTP/1.1 201"));
        assert_eq!(arrived.recv().unwrap(), "photo.jpg");
        assert_eq!(fs::read(share.join("photo.jpg")).unwrap(), b"abc");
        // The first one stays.
        assert!(put("photo.jpg", "3", b"new").starts_with("HTTP/1.1 201"));
        assert_eq!(arrived.recv().unwrap(), "photo (2).jpg");
        assert_eq!(fs::read(share.join("photo.jpg")).unwrap(), b"abc");
        assert!(put("big", "99999999999999999", b"").starts_with("HTTP/1.1 507"));
        assert!(put("wrong", "-5", b"").starts_with("HTTP/1.1 400"));
        assert!(put("..", "1", b"a").starts_with("HTTP/1.1 400"));
        assert!(
            ask(
                &server,
                &format!("DELETE /{secret}/photo.jpg HTTP/1.1\r\n\r\n"),
                b""
            )
            .starts_with("HTTP/1.1 405")
        );
        let long = format!(
            "GET /{secret}/ HTTP/1.1\r\nA: {}\r\n\r\n",
            "x".repeat(20_000)
        );
        assert!(!ask(&server, &long, b"").contains("photo"));

        // One that connected before the page was closed gets nothing any more.
        let place = server.place;
        let mut late = TcpStream::connect(place).unwrap();
        write!(late, "GET /{secret}/ HTTP/1.1\r\n").unwrap();
        thread::sleep(Duration::from_millis(100));
        drop(server);
        thread::sleep(Duration::from_millis(100));
        let _ = late.write_all(b"\r\n");
        let mut answer = Vec::new();
        let _ = late.read_to_end(&mut answer);
        assert!(answer.is_empty());
        assert!(TcpStream::connect(place).is_err());
        // Nothing half finished is left.
        assert_eq!(fs::read_dir(&share).unwrap().count(), 4);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_of_files() {
        assert_eq!(safe_name("a/b\\c.txt").as_deref(), Some("bc.txt"));
        assert_eq!(safe_name(".bashrc").as_deref(), Some("bashrc"));
        assert_eq!(
            safe_name("evil.desktop").as_deref(),
            Some("evil.desktop.txt")
        );
        assert_eq!(safe_name("...").as_deref(), None);
        assert!(safe_name(&"ž".repeat(300)).unwrap().len() <= 200);
        assert_eq!(decoded(&encoded("ž & ü%.txt")), "ž & ü%.txt");
        assert_eq!(decoded("100%"), "100%");
    }
}
