// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The rack's settings in ndi.json, beside the Tap's log.
//!
//! Why a separate file: the file format is one job, apart from the API (Application Programming Interface, lib.rs). lib.rs calls `save` after each
//! POST and `load` at start.
//!
//! The file holds only the settings: for each transmitter `enable`, `src` and `name`; for each receiver `enable`
//! and `source`.

use crate::{default_transmitter_name, state, SLOTS};
use serde_json::{json, Value};
use std::path::PathBuf;
use wbs_rackio::lock;

/// Gives the path of ndi.json: the folder of the Tap's log.
///
/// Why: the Tap keeps each plugin's settings beside its log.
fn file() -> PathBuf {
    wbs_log::log_path().with_file_name("ndi.json")
}

/// Writes the settings of the rack into ndi.json. An error goes into the log.
///
/// Why: the rack must come back as it was after a restart of the Tap.
pub(crate) fn save() {
    let settings = {
        let rack = lock(state());
        json!({
            "tx": rack.transmitters.iter().map(|transmitter| json!({"enable": transmitter.enable, "src": transmitter.flow, "name": transmitter.name})).collect::<Vec<_>>(),
            "rx": rack.receivers.iter().map(|receiver| json!({"enable": receiver.enable, "source": receiver.source})).collect::<Vec<_>>(),
        })
    };
    if let Err(write_error) = std::fs::write(file(), serde_json::to_string_pretty(&settings).unwrap_or_default()) {
        wbs_log::warn("ndi", &format!("could not save {}: {write_error}", file().display()));
    }
}

/// Reads ndi.json into the rack's state. A missing or bad file changes nothing.
///
/// Why: `start` calls this before it starts the threads, so that the threads use the saved settings.
pub(crate) fn load() {
    let Some(settings) = std::fs::read_to_string(file()).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()) else { return };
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
    }
}
