// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The rack's settings in ndi.json, beside the Tap's log.
//!
//! Why a separate file: the file format is one job, apart from the API (Application Programming Interface, lib.rs). lib.rs calls `save` after each
//! POST and `load` at start.
//!
//! The file holds only the settings: for each transmitter `enable`, `src` and `name`; for each receiver `enable`,
//! `source` and `video`; and `video_gateway`, the address of the outside video gateway.
//!
//! A save never writes over ndi.json itself: it writes ndi.json.new in the same folder, then renames it over
//! ndi.json. A Tap that stops in the middle of a save leaves the old ndi.json whole.

use crate::{default_transmitter_name, state, SLOTS};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use wbs_rackio::lock;

/// Gives the path of ndi.json: the folder of the Tap's log.
///
/// Why: the Tap keeps each plugin's settings beside its log.
fn file() -> PathBuf {
    wbs_log::log_path().with_file_name("ndi.json")
}

/// Writes a new file beside `path` with `write_contents`, then puts it in the place of `path`. The new file is on
/// the disk before the rename.
///
/// Why: a stop or an error in the middle of the write must leave the old file whole. `write_contents` is a
/// parameter so that a test can stop a save halfway.
fn replace_file(path: &Path, write_contents: impl FnOnce(&mut File) -> std::io::Result<()>) -> std::io::Result<()> {
    let temporary = path.with_extension("json.new");
    let mut new_file = File::create(&temporary)?;
    write_contents(&mut new_file)?;
    new_file.sync_all()?;
    std::fs::rename(&temporary, path)
}

/// Writes the settings of the rack into ndi.json. An error goes into the log.
///
/// Why: the rack must come back as it was after a restart of the Tap.
pub(crate) fn save() {
    // Why: two POSTs at the same time must not write the one new file together, and the later settings must win.
    static SAVING: Mutex<()> = Mutex::new(());
    let _saving = lock(&SAVING);
    let settings = {
        let rack = lock(state());
        json!({
            "tx": rack.transmitters.iter().map(|transmitter| json!({"enable": transmitter.enable, "src": transmitter.flow, "name": transmitter.name})).collect::<Vec<_>>(),
            "rx": rack.receivers.iter().map(|receiver| json!({"enable": receiver.enable, "source": receiver.source, "video": receiver.video.enable})).collect::<Vec<_>>(),
            "video_gateway": rack.video_gateway,
        })
    };
    let text = serde_json::to_string_pretty(&settings).unwrap_or_default();
    if let Err(write_error) = replace_file(&file(), |new_file| new_file.write_all(text.as_bytes())) {
        wbs_log::warn("ndi", &format!("could not save {}: {write_error}", file().display()));
    }
}

/// Gives the settings in the file at `path`, or None when there is no file (the first start). A file that is there
/// but cannot be read, or is not JSON (JavaScript Object Notation), gives the reason.
///
/// Why: `load` logs the reason, so that lost settings do not go unseen.
fn read_settings(path: &Path) -> Result<Option<Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(read_error) if read_error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(read_error) => return Err(read_error.to_string()),
    };
    serde_json::from_str(&text).map(Some).map_err(|parse_error| format!("not JSON: {parse_error}"))
}

/// Reads ndi.json into the rack's state. A missing file changes nothing. A bad file changes nothing and gives a
/// warning in the log.
///
/// Why: `start` calls this before it starts the threads, so that the threads use the saved settings.
pub(crate) fn load() {
    let settings = match read_settings(&file()) {
        Ok(Some(settings)) => settings,
        Ok(None) => return,
        Err(reason) => {
            wbs_log::warn("ndi", &format!("could not read {}: {reason}; the saved settings are not used", file().display()));
            return;
        }
    };
    let mut rack = lock(state());
    for (index, saved) in settings["tx"].as_array().into_iter().flatten().take(SLOTS).enumerate() {
        let transmitter = &mut rack.transmitters[index];
        transmitter.enable = saved["enable"].as_bool().unwrap_or(false);
        transmitter.flow = saved["src"].as_str().unwrap_or_default().to_string();
        transmitter.name = saved["name"].as_str().filter(|name| !name.is_empty()).map(String::from).unwrap_or_else(|| default_transmitter_name(index + 1));
    }
    for (index, saved) in settings["rx"].as_array().into_iter().flatten().take(SLOTS).enumerate() {
        rack.receivers[index].enable = saved["enable"].as_bool().unwrap_or(false);
        rack.receivers[index].source = saved["source"].as_str().unwrap_or_default().to_string();
        rack.receivers[index].video.enable = saved["video"].as_bool().unwrap_or(false);
    }
    // A file from before the video has no address: the default stays.
    if let Some(address) = settings["video_gateway"].as_str().and_then(|address| crate::video::gateway_address(address).ok()) {
        rack.video_gateway = address;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives an empty folder for one test. Why: the tests run at the same time.
    fn empty_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("wbs-ndi-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn an_interrupted_save_leaves_the_old_file_whole() {
        let folder = empty_folder("interrupted");
        let path = folder.join("ndi.json");
        let old = r#"{"tx": [], "rx": [{"enable": true, "source": "old"}]}"#;
        std::fs::write(&path, old).unwrap();

        // Half of the new file is written, then the save stops.
        let outcome = replace_file(&path, |new_file| {
            new_file.write_all(br#"{"tx": [], "rx": [{"ena"#)?;
            Err(ErrorKind::Interrupted.into())
        });
        assert!(outcome.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old);

        // The half file that stays behind does not stop the next save.
        replace_file(&path, |new_file| new_file.write_all(b"{}")).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
        assert!(!folder.join("ndi.json.new").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_saved_file_that_cannot_be_read_gives_a_reason() {
        let folder = empty_folder("unreadable");
        let path = folder.join("ndi.json");
        assert_eq!(read_settings(&path), Ok(None));
        std::fs::write(&path, r#"{"tx": [{"ena"#).unwrap();
        assert!(read_settings(&path).unwrap_err().starts_with("not JSON"));
        std::fs::write(&path, r#"{"tx": []}"#).unwrap();
        assert_eq!(read_settings(&path), Ok(Some(json!({"tx": []}))));
        // A folder in the place of the file: it is there, and it cannot be read.
        assert!(read_settings(&folder).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
