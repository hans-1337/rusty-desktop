// SPDX-License-Identifier: GPL-3.0-only

//! Copying and pasting, also between programs.
//!
//! A program that copies something only tells in which formats it has it. The
//! content goes through a pipe when somebody pastes it. That happens in a
//! thread, so a slow program on the other end can't stop ours.

use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, LazyLock},
    thread,
};

use smithay_client_toolkit::{
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::DataOfferHandler,
        data_source::{CopyPasteSource, DataSourceHandler},
    },
    reexports::{
        calloop::{LoopHandle, channel},
        client::{
            Dispatch, QueueHandle,
            globals::GlobalList,
            protocol::{
                wl_data_device::WlDataDevice, wl_data_device_manager::WlDataDeviceManager,
                wl_data_source::WlDataSource, wl_seat::WlSeat,
            },
        },
    },
};

/// How file managers call a list of files.
const FILES: &str = "text/uri-list";
/// The same, and whether they should be moved: "cut" or "copy" comes first.
const GNOME_FILES: &str = "x-special/gnome-copied-files";
/// Next to the list: "1" means that the files should be moved.
const KDE_CUT: &str = "application/x-kde-cutselection";
/// Nobody pastes more than this by intention.
const MOST: u64 = 256 << 20;

/// Something that may take a while, so it is only made when it is needed.
pub type Data = Arc<LazyLock<Vec<u8>, Box<dyn FnOnce() -> Vec<u8> + Send>>>;

#[derive(Default)]
pub struct Clipboard {
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    /// What we copied. Without this, others couldn't paste it anymore.
    source: Option<CopyPasteSource>,
    content: Arc<Vec<(&'static str, Data)>>,
}

impl Clipboard {
    pub fn new<T>(globals: &GlobalList, qh: &QueueHandle<T>) -> Self
    where
        T: Dispatch<WlDataDeviceManager, smithay_client_toolkit::globals::GlobalData> + 'static,
    {
        Clipboard {
            manager: DataDeviceManagerState::bind(globals, qh).ok(),
            ..Default::default()
        }
    }

    pub fn add_seat<T>(&mut self, qh: &QueueHandle<T>, seat: &WlSeat)
    where
        T: Dispatch<
                WlDataDevice,
                smithay_client_toolkit::data_device_manager::data_device::DataDeviceData,
            > + DataDeviceHandler
            + DataOfferHandler
            + 'static,
        T: Dispatch<
                smithay_client_toolkit::reexports::client::protocol::wl_data_offer::WlDataOffer,
                smithay_client_toolkit::data_device_manager::data_offer::DataOfferData,
            >,
    {
        if self.device.is_none() {
            let manager = self.manager.as_ref();
            self.device = manager.map(|manager| manager.get_data_device(qh, seat));
        }
    }

    /// `serial` is the number of the key or click that asked for it.
    pub fn copy<T>(
        &mut self,
        qh: &QueueHandle<T>,
        serial: u32,
        content: Vec<(&'static str, Vec<u8>)>,
    ) where
        T: Dispatch<
                WlDataSource,
                smithay_client_toolkit::data_device_manager::data_source::DataSourceData,
            > + DataSourceHandler
            + 'static,
    {
        let ready = |data: Vec<u8>| -> Data { Arc::new(LazyLock::new(Box::new(|| data))) };
        let content = content.into_iter().map(|(kind, data)| (kind, ready(data)));
        self.copy_data(qh, serial, content.collect());
    }

    /// The same for something that is still being made.
    pub fn copy_data<T>(
        &mut self,
        qh: &QueueHandle<T>,
        serial: u32,
        content: Vec<(&'static str, Data)>,
    ) where
        T: Dispatch<
                WlDataSource,
                smithay_client_toolkit::data_device_manager::data_source::DataSourceData,
            > + DataSourceHandler
            + 'static,
    {
        let (Some(manager), Some(device)) = (&self.manager, &self.device) else {
            return;
        };
        let source = manager.create_copy_paste_source(qh, content.iter().map(|(kind, _)| *kind));
        source.set_selection(device, serial);
        self.content = Arc::new(content);
        self.source = Some(source);
    }

    /// Somebody pastes what we copied.
    pub fn send(&self, kind: &str, mut pipe: WritePipe) {
        let (content, kind) = (self.content.clone(), kind.to_string());
        thread::spawn(move || {
            if let Some((_, data)) = content.iter().find(|(other, _)| *other == kind) {
                // The other end may close early, that's its decision.
                let _ = pipe.write_all(data);
            }
        });
    }

    /// Another program copied something, so ours is gone.
    pub fn cancelled(&mut self, source: &WlDataSource) {
        if (self.source.as_ref()).is_some_and(|ours| ours.inner() == source) {
            self.source = None;
            self.content = Arc::default();
        }
    }

    /// The formats of what can be pasted now.
    pub fn kinds(&self) -> Vec<String> {
        let offer = (self.device.as_ref()).and_then(|device| device.data().selection_offer());
        offer.map_or(Vec::new(), |offer| {
            offer.with_mime_types(|kinds| kinds.to_vec())
        })
    }

    pub fn has_files(&self) -> bool {
        self.kinds().iter().any(|kind| kind == FILES)
    }

    /// Reads what was copied, in one of these formats. `done` gets it later.
    pub fn paste<T: 'static>(
        &self,
        events: &LoopHandle<'static, T>,
        wanted: &[&str],
        done: impl FnOnce(&mut T, Vec<u8>) + 'static,
    ) {
        let kinds = self.kinds();
        let kind = wanted
            .iter()
            .find(|kind| kinds.iter().any(|other| other == *kind));
        let offer = (self.device.as_ref()).and_then(|device| device.data().selection_offer());
        let (Some(kind), Some(offer)) = (kind, offer) else {
            return;
        };
        let pipe = match offer.receive(kind.to_string()) {
            Ok(pipe) => pipe,
            Err(err) => return eprintln!("Couldn't paste: {err}"),
        };
        let (sender, finished) = channel::channel();
        let mut done = Some(done);
        let added = events.insert_source(finished, move |event, _, data| {
            if let channel::Event::Msg(text) = event
                && let Some(done) = done.take()
            {
                done(data, text);
            }
        });
        if let Err(err) = added {
            return eprintln!("Couldn't paste: {err}");
        }
        thread::spawn(move || {
            let mut text = Vec::new();
            match pipe.take(MOST).read_to_end(&mut text) {
                Ok(_) => drop(sender.send(text)),
                Err(err) => eprintln!("Couldn't paste: {err}"),
            }
        });
    }

    /// Calls `done` with the copied files, and whether they should be moved.
    pub fn paste_files<T: 'static>(
        &self,
        events: &LoopHandle<'static, T>,
        done: impl FnOnce(&mut T, Vec<PathBuf>, bool) + 'static,
    ) {
        // KDE's programs have a separate mark for "cut", all others put it into
        // their own list.
        self.paste(events, &[GNOME_FILES, FILES], move |data, text| {
            let (files, cut) = read_files(&String::from_utf8_lossy(&text));
            if !files.is_empty() {
                done(data, files, cut);
            }
        });
    }
}

/// Files in all formats that file managers understand.
pub fn files(paths: &[PathBuf], cut: bool) -> Vec<(&'static str, Vec<u8>)> {
    let links: Vec<String> = (paths.iter())
        .map(|path| format!("file://{}", crate::files::escaped(path)))
        .collect();
    let mark = if cut { "cut" } else { "copy" };
    let plain: Vec<_> = paths.iter().map(|path| path.to_string_lossy()).collect();
    let plain = plain.join("\n").into_bytes();
    vec![
        (GNOME_FILES, format!("{mark}\n{}", links.join("\n")).into()),
        (FILES, format!("{}\r\n", links.join("\r\n")).into()),
        (KDE_CUT, if cut { b"1".into() } else { b"0".into() }),
        ("text/plain;charset=utf-8", plain.clone()),
        ("UTF8_STRING", plain.clone()),
        ("text/plain", plain),
    ]
}

fn read_files(text: &str) -> (Vec<PathBuf>, bool) {
    let mut lines = text.lines().map(str::trim).peekable();
    let cut = lines.peek() == Some(&"cut");
    let files = lines
        .filter_map(|line| line.strip_prefix("file://"))
        // A name of a computer can stand before the path.
        .filter_map(|link| link.find('/').map(|start| &link[start..]))
        .map(crate::files::unescaped)
        .collect();
    (files, cut)
}

/// Connects the clipboard of a program with the messages of the window manager.
/// `$data.clipboard` has to be a `Clipboard`.
#[macro_export]
macro_rules! handle_clipboard {
    ($app:ty) => {
        const _: () = {
            use smithay_client_toolkit::{
                data_device_manager::{
                    WritePipe,
                    data_device::DataDeviceHandler,
                    data_offer::{DataOfferHandler, DragOffer},
                    data_source::DataSourceHandler,
                },
                reexports::client::{
                    Connection, QueueHandle,
                    protocol::{
                        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
                        wl_data_source::WlDataSource, wl_surface::WlSurface,
                    },
                },
            };
            type Qh = QueueHandle<$app>;

            impl DataDeviceHandler for $app {
                fn enter(
                    &mut self,
                    _: &Connection,
                    _: &Qh,
                    _: &WlDataDevice,
                    _: f64,
                    _: f64,
                    _: &WlSurface,
                ) {
                }
                fn leave(&mut self, _: &Connection, _: &Qh, _: &WlDataDevice) {}
                fn motion(&mut self, _: &Connection, _: &Qh, _: &WlDataDevice, _: f64, _: f64) {}
                fn selection(&mut self, _: &Connection, _: &Qh, _: &WlDataDevice) {}
                fn drop_performed(&mut self, _: &Connection, _: &Qh, _: &WlDataDevice) {}
            }

            impl DataOfferHandler for $app {
                fn source_actions(
                    &mut self,
                    _: &Connection,
                    _: &Qh,
                    _: &mut DragOffer,
                    _: DndAction,
                ) {
                }
                fn selected_action(
                    &mut self,
                    _: &Connection,
                    _: &Qh,
                    _: &mut DragOffer,
                    _: DndAction,
                ) {
                }
            }

            impl DataSourceHandler for $app {
                fn accept_mime(
                    &mut self,
                    _: &Connection,
                    _: &Qh,
                    _: &WlDataSource,
                    _: Option<String>,
                ) {
                }
                fn send_request(
                    &mut self,
                    _: &Connection,
                    _: &Qh,
                    _: &WlDataSource,
                    kind: String,
                    pipe: WritePipe,
                ) {
                    self.clipboard.send(&kind, pipe);
                }
                fn cancelled(&mut self, _: &Connection, _: &Qh, source: &WlDataSource) {
                    self.clipboard.cancelled(source);
                }
                fn dnd_dropped(&mut self, _: &Connection, _: &Qh, _: &WlDataSource) {}
                fn dnd_finished(&mut self, _: &Connection, _: &Qh, _: &WlDataSource) {}
                fn action(&mut self, _: &Connection, _: &Qh, _: &WlDataSource, _: DndAction) {}
            }
        };
        smithay_client_toolkit::delegate_data_device!($app);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_survive_the_clipboard() {
        let paths = ["/home/a b/ž%.txt", "/x"].map(PathBuf::from).to_vec();
        for cut in [true, false] {
            let formats = files(&paths, cut);
            let text = |kind: &str| {
                let (_, data) = formats.iter().find(|(other, _)| *other == kind).unwrap();
                String::from_utf8(data.clone()).unwrap()
            };
            assert_eq!(read_files(&text(GNOME_FILES)), (paths.clone(), cut));
            assert_eq!(read_files(&text(FILES)), (paths.clone(), false));
        }
        let other = "# a comment\r\nfile://computer/a%20b\r\nhttps://example.org\r\n";
        assert_eq!(read_files(other).0, [PathBuf::from("/a b")]);
        assert_eq!(read_files("just text"), (vec![], false));
    }
}
