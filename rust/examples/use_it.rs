// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! An NDI audio source of the M776 on its own: a 1 kHz tone at −20 dBFS (+4 dBu) for 10 s, named "MY TONE".
//! Run it in the Audio Tap: `cargo run -p wbs-ndi --example use_it`. It needs the NDI runtime.
use wbs_ndi::ndi::{lib, Sender};

fn main() -> Result<(), String> {
    println!("{}", lib()?.version()); // the reason when the runtime is not installed
    let tx = Sender::new("MY TONE").ok_or("NDI refused the sender")?;
    let block: Vec<f32> = (0..480).map(|n| 0.1 * (std::f32::consts::TAU * n as f32 / 48.0).sin()).collect();
    for _ in 0..1000 {
        tx.send(48_000, &[block.clone(), block.clone()]); // one Vec for each channel, MXL level
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    println!("{} receivers took it", tx.connections());
    Ok(())
}
