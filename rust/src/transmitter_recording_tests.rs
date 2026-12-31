// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The blocks that a transmitter sends in a run that is the same each time, compared with
//! `tests/golden/recorded-transmitter.json`, and the proof that a warm pass allocates nothing, frees nothing and opens no file
//! (WardBeckSystems/WBSps.ca-Site-building-tools#64). The sender of the test writes what it gets into a flow.
//!
//! See receiver_tests.rs for the clock, the golden files and the whole recording.

use super::*;
use crate::receivers::receiver_tests::{in_its_own_process, write_recording, STEP};
use serde_json::json;
use wbs_mxl::{engine, MxlFlow};
use wbs_pass_proof::{watch, Found, Noise, Recording, TestClock};

/// The slot of the test.
const INDEX: usize = 2;

/// Writes each block into the flow "wbs-ndi-sent".
struct RecordingSender(Arc<MxlFlow>, std::cell::RefCell<Vec<Vec<f64>>>);

impl RecordingSender {
    fn new() -> RecordingSender {
        let home = engine();
        let flow = Arc::new(MxlFlow::new(&home.shared_memory_base_folder(), &home.domain_id(), "wbs-ndi-sent", "SENT", 48_000, 2, 480_000, 256, "rack"));
        flow.birth();
        flow.set_clock_locked(false);
        wbs_mxl::register_flow(flow.clone());
        RecordingSender(flow, (0..2).map(|_| Vec::with_capacity(MAXIMUM_BLOCK)).collect::<Vec<_>>().into())
    }
}

impl Output for RecordingSender {
    fn add_connection_metadata(&self, _element: &str) {}
    fn send(&self, _rate: u32, channels: &[Vec<f32>], _room: &mut Vec<f32>) {
        let mut block = self.1.borrow_mut();
        for (kept, channel) in block.iter_mut().zip(channels) {
            kept.clear();
            kept.extend(channel.iter().map(|sample| f64::from(*sample)));
        }
        self.0.write_planar(&block);
    }
    fn connections(&self) -> i32 {
        1
    }
    fn tally(&self) -> ndi::Tally {
        ndi::Tally::default()
    }
}

/// Drives a transmitter of `source` for `steps` steps. `step` gets the number of the step and what its pass did.
fn drive(source: &mut Noise, recording: &mut Recording, steps: usize, step: &mut dyn FnMut(usize, Found)) {
    lock(state()).transmitters[INDEX].flow = source.flow.flow_id.clone();
    let news = Arc::new(TransmitterNews::default());
    let mut clerk = TransmitterClerk { index: INDEX, news: news.clone(), stop: Arc::default() };
    let mut transmitter = Transmitter::new(INDEX, |_| Ok(RecordingSender::new()), Opener::new(1), &news);
    transmitter.refuse = || None;
    for _look in 0..2 {
        transmitter.pass();
        transmitter.opener.desk().look(TestClock::now(), &mut clerk);
        recording.follow();
    }
    for number in 0..steps {
        TestClock::advance(STEP);
        // The source rests each seventh step and gives its frames with the next; once it gives more than a block.
        match number % 7 {
            _ if number == 200 => source.write(MAXIMUM_BLOCK + 1000),
            0 => {}
            1 => source.write(480),
            _ => source.write(240),
        }
        if number % 100 == 50 {
            transmitter.counts.now();
        }
        let found = watch(|| {
            transmitter.pass();
        });
        transmitter.opener.desk().look(TestClock::now(), &mut clerk);
        recording.take();
        step(number, found);
    }
}

#[test]
fn the_recorded_blocks_of_a_transmitter_are_the_same() {
    in_its_own_process("transmitters::recording_tests::the_recorded_blocks_of_a_transmitter_are_the_same", || {
        TestClock::start_again();
        let mut source = Noise::new("test-ndi-source", 2, 0.3);
        let mut recording = Recording::new("wbs-ndi-sent");
        drive(&mut source, &mut recording, 400, &mut |_, _| {});
        write_recording(&recording, "transmitter");
        let status = crate::status();
        let transmitter = &status["tx"][INDEX];
        let told = json!({"label": transmitter["src_label"], "channels": transmitter["channels"], "rate": transmitter["rate"], "dbfs": transmitter["dbfs"], "error": transmitter["error"], "connections": transmitter["connections"]});
        let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/recorded-transmitter.json");
        Recording::check(&golden, &json!({"flows": recording.digests(), "told": told}));
    });
}

/// Also in the passes that read the connections and the tally.
#[test]
fn a_warm_pass_of_a_transmitter_allocates_nothing_and_opens_no_file() {
    in_its_own_process("transmitters::recording_tests::a_warm_pass_of_a_transmitter_allocates_nothing_and_opens_no_file", || {
        TestClock::start_again();
        let mut source = Noise::new("test-ndi-source", 2, 0.3);
        drive(&mut source, &mut Recording::new("wbs-ndi-sent"), 400, &mut |number, found| {
            if number > 2 {
                assert_eq!(found, Found::NOTHING, "step {number}");
            }
        });
    });
}

/// An input that opens while the install profile allows no transmitter is there when the profile allows it again.
#[test]
fn an_input_that_opens_while_refused_is_kept() {
    in_its_own_process("transmitters::recording_tests::an_input_that_opens_while_refused_is_kept", || {
        let source = Noise::new("test-ndi-source", 2, 0.3);
        lock(state()).transmitters[INDEX].flow = source.flow.flow_id.clone();
        let news = Arc::new(TransmitterNews::default());
        let mut clerk = TransmitterClerk { index: INDEX, news: news.clone(), stop: Arc::default() };
        let mut transmitter = Transmitter::new(INDEX, |_| Ok(RecordingSender::new()), Opener::new(1), &news);
        transmitter.refuse = || None;
        transmitter.pass();
        transmitter.opener.desk().look(TestClock::now(), &mut clerk);
        transmitter.refuse = || Some("no transmitters".into());
        transmitter.pass();
        transmitter.refuse = || None;
        transmitter.pass();
        assert!(transmitter.reader.is_some() && transmitter.sender.is_some());
    });
}
