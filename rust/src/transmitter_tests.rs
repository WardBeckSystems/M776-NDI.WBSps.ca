// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The tests of the passes of a transmitter (transmitters.rs), sample by sample, with a sender of the test in place of
//! the NDI (Network Device Interface) sender.

use super::{Output, Transmitter};
use crate::clerk::{TransmitterClerk, TransmitterNews};
use crate::{ndi, state};
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wbs_mxl::{engine, MxlFlow};
use wbs_rackio::block_loop::BlockWorker;
use wbs_rackio::opener::Opener;
use wbs_rackio::{lock, RING_SECONDS};

thread_local! {
    /// The blocks that the sender of the test got: the rate and the channels.
    static SENT: RefCell<Vec<(u32, Vec<Vec<f32>>)>> = const { RefCell::new(Vec::new()) };
}

struct TestSender;

impl Output for TestSender {
    fn add_connection_metadata(&self, _element: &str) {}
    fn send(&self, rate: u32, channels: &[Vec<f32>], _room: &mut Vec<f32>) {
        SENT.with(|sent| sent.borrow_mut().push((rate, channels.to_vec())));
    }
    fn connections(&self) -> i32 {
        0
    }
    fn tally(&self) -> ndi::Tally {
        ndi::Tally::default()
    }
}

/// Gives a registered flow that has its ring and keeps its own place.
fn source_flow(id: &str) -> Arc<MxlFlow> {
    // The rings of a test are in a folder of its own (wbs_log::test_folder), not in one that two programs share.
    std::env::remove_var("WBS_SHM_BASE");
    let media_engine = engine();
    let flow = Arc::new(MxlFlow::new(&media_engine.shared_memory_base_folder(), &media_engine.domain_id(), id, id, 48_000, 2, 48_000 * RING_SECONDS, 256, "rack"));
    flow.birth();
    flow.set_clock_locked(false);
    wbs_mxl::register_flow(flow.clone());
    flow
}

/// Each pass sends what came into the flow, sample for sample, one time; a still input is looked at again after 2
/// milliseconds.
#[test]
fn a_pass_sends_the_new_samples() {
    let source = source_flow("wbs-ndi-transmitter-test");
    lock(state()).transmitters[1].flow = source.flow_id.clone();
    let news = Arc::new(TransmitterNews::default());
    let mut transmitter = Transmitter::new(1, |_| Ok(TestSender), Opener::new(1), &news);
    transmitter.refuse = || None;
    let mut clerk = TransmitterClerk { index: 1, news, stop: Arc::default() };
    assert_eq!(transmitter.pass(), Duration::from_millis(2), "the opener thread looks for the flow");
    transmitter.opener.desk().look(Instant::now(), &mut clerk);

    assert_eq!(transmitter.pass(), Duration::from_millis(2), "nothing new yet");
    let block: Vec<Vec<f64>> = [1.0, -1.0].iter().map(|sign| (0..480).map(|frame_index| sign * frame_index as f64 / 1000.0).collect()).collect();
    source.write_planar(&block);
    assert_eq!(transmitter.pass(), Duration::ZERO);
    assert_eq!(transmitter.pass(), Duration::from_millis(2));
    let expected: Vec<Vec<f32>> = block.iter().map(|channel| channel.iter().map(|sample| *sample as f32).collect()).collect();
    assert_eq!(SENT.with(|sent| sent.take()), vec![(48_000, expected)]);
    assert_eq!(lock(state()).transmitters[1].peak, vec![0.479, 0.479]);

    transmitter.refuse = || Some("no transmitters".into());
    assert_eq!(transmitter.pass(), Duration::from_millis(250));
    assert!(transmitter.sender.is_none(), "a refused transmitter has no sender");

    lock(state()).transmitters[1].flow.clear();
    wbs_mxl::unregister_flow(&source.flow_id);
    source.close();
}
