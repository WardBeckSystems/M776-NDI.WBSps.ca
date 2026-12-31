// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receive buffer of an NDI (Network Device Interface) receiver: the NDI frames go in when they arrive; the pacing
//! loop (receivers.rs) takes the samples out on the clock.
//!
//! Why a separate file: to absorb the network's jitter is one job, apart from the receiver thread (receivers.rs). Before
//! NDI.WBSps.ca#2 the receiver wrote each frame into the ring when it arrived, so the network's jitter went into the
//! ring.

use std::collections::VecDeque;

/// The jitter that the buffer absorbs: 40 milliseconds more than the largest frame.
///
/// Why: a frame can come up to 15 milliseconds early or late on a busy network (±15 milliseconds = 30 milliseconds of
/// swing), and the pacing loop takes the samples in 5 millisecond steps. 40 milliseconds holds both.
pub(crate) const JITTER_SECONDS: f64 = 0.040;

/// The buffer above its target that the receiver keeps before it drops the oldest samples: 100 milliseconds.
///
/// Why: a source whose clock is faster than the Tap's fills the buffer slowly. Without a limit, the delay grows.
pub(crate) const HEADROOM_SECONDS: f64 = 0.100;

/// The samples of one NDI receiver between the network and the ring, with its underruns and overruns.
///
/// Why: the pacing loop writes `rate` samples each second on the TAI (International Atomic Time) clock, whatever the
/// network does. The buffer gives it the samples, or silence when it is empty.
pub(crate) struct Fifo {
    channels: Vec<VecDeque<f64>>,
    rate: u32,
    /// The largest frame seen, in samples. The target is this plus `JITTER_SECONDS`.
    frame: usize,
    /// True after the buffer filled to its target; false again when it goes empty.
    primed: bool,
    /// The number of times the buffer went empty while audio came (the pacing loop wrote silence).
    pub(crate) underruns: u64,
    /// The number of times the buffer went above its limit (the oldest samples were dropped).
    pub(crate) overruns: u64,
}

impl Fifo {
    /// Makes an empty buffer of `channel_count` channels at `rate` hertz.
    ///
    /// Why: each format of the source (width, rate) has its own buffer; a change makes a new one.
    pub(crate) fn new(channel_count: usize, rate: u32) -> Self {
        // Room for the largest target, the headroom and one more frame, so that a push allocates nothing.
        let room = rate as usize / 2;
        Fifo { channels: (0..channel_count).map(|_| VecDeque::with_capacity(room)).collect(), rate, frame: 0, primed: false, underruns: 0, overruns: 0 }
    }

    /// Makes the buffer empty, as a new one. Why: another source of the same format starts from nothing, and allocates nothing.
    pub(crate) fn clear(&mut self) {
        self.channels.iter_mut().for_each(VecDeque::clear);
        (self.frame, self.primed, self.underruns, self.overruns) = (0, false, 0, 0);
    }

    /// Gives the level that the buffer fills to before it gives audio: the largest frame plus `JITTER_SECONDS`.
    ///
    /// Why: a source that sends large frames (one for each video frame) needs a buffer larger than one frame.
    pub(crate) fn target(&self) -> usize {
        self.frame + (self.rate as f64 * JITTER_SECONDS) as usize
    }

    /// Gives the number of samples in the buffer (each channel).
    ///
    /// Why: GET /api/ndi gives it as `.rx[n].buffer_ms`.
    pub(crate) fn sample_count(&self) -> usize {
        self.channels.first().map_or(0, VecDeque::len)
    }

    /// Puts one frame into the buffer. A buffer above its target plus `HEADROOM_SECONDS` drops its oldest samples
    /// down to the target (one overrun).
    ///
    /// Why: the receiver thread calls this when a frame arrives; it never writes the ring itself.
    pub(crate) fn push(&mut self, frame: &[Vec<f64>]) {
        let sample_count = frame.iter().map(Vec::len).min().unwrap_or(0);
        if frame.len() != self.channels.len() || sample_count == 0 {
            return;
        }
        self.frame = self.frame.max(sample_count).min(self.rate as usize / 10);
        for (queue, channel) in self.channels.iter_mut().zip(frame) {
            queue.extend(&channel[..sample_count]);
        }
        let limit = self.target() + (self.rate as f64 * HEADROOM_SECONDS) as usize;
        if self.sample_count() > limit {
            let drop = self.sample_count() - self.target();
            for queue in &mut self.channels {
                queue.drain(..drop);
            }
            self.overruns += 1;
        }
    }

    /// Takes `sample_count` samples of each channel into `samples`. Until the buffer fills to its target, it gives silence. When it
    /// has fewer than `sample_count`, it gives what it has and silence after that (one underrun), and fills to its
    /// target again.
    ///
    /// Why: the pacing loop must write exactly `sample_count` samples each tick, so that the ring moves on the clock.
    pub(crate) fn take_into(&mut self, sample_count: usize, samples: &mut [Vec<f64>]) {
        if !self.primed && self.sample_count() >= self.target() && self.sample_count() > 0 {
            self.primed = true;
        }
        let available = if self.primed { self.sample_count().min(sample_count) } else { 0 };
        if self.primed && available < sample_count {
            self.underruns += 1;
            self.primed = false;
        }
        for (queue, channel) in self.channels.iter_mut().zip(samples) {
            channel.clear();
            channel.extend(queue.drain(..available));
            channel.resize(sample_count, 0.0);
        }
    }

    /// Takes like `take_into`, into new lists. Why: the tests take one block at a time with it.
    #[cfg(test)]
    pub(crate) fn take(&mut self, sample_count: usize) -> Vec<Vec<f64>> {
        let mut samples = vec![Vec::new(); self.channels.len()];
        self.take_into(sample_count, &mut samples);
        samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wbs_mxl::ClockedWriter;

    /// A small random number generator (a linear congruential generator), so that the test is the same each run.
    ///
    /// Why: the test needs jitter that looks random, without a dependency.
    struct LinearCongruentialGenerator(u64);
    impl LinearCongruentialGenerator {
        /// Gives a number from −1.0 to 1.0. Why: the jitter of one frame, as a fraction of its maximum.
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        }
    }

    /// Why: frames of 5 milliseconds that arrive with ±15 milliseconds of jitter must go into the ring without a gap, a drop or a
    /// slip, in their order (NDI.WBSps.ca#2).
    #[test]
    fn jitter_is_absorbed() {
        let rate = 48000u32;
        let frame = 240usize;
        let mut random = LinearCongruentialGenerator(7);
        // The arrival times (in samples) of 6000 frames (30 seconds): the network's delay swings from 0 to 30
        // milliseconds and back each 300 milliseconds (±15 milliseconds around its mean), with ±1 millisecond of noise;
        // the frames stay in order (NDI runs on TCP (Transmission Control Protocol)).
        let mut last = 0u64;
        let arrivals: Vec<(u64, usize)> = (0..6000)
            .map(|frame_index| {
                let phase = (frame_index * frame) % 14400;
                let delay = if phase < 7200 { phase } else { 14400 - phase } as f64 * 0.2;
                let arrival = 10_000.0 + (frame_index * frame) as f64 + delay + random.next() * 48.0;
                last = last.max(arrival as u64);
                (last, frame_index)
            })
            .collect();
        let mut fifo = Fifo::new(1, rate);
        let mut writer = ClockedWriter::default();
        let mut next_at = None;
        let mut out = Vec::new();
        let mut arrival_index = 0;
        let start = 1_000_000_000u64;
        // The pacing loop: each millisecond the frames that arrived go in; each 5 milliseconds (240 samples) the due
        // samples go out.
        let mut time = 0u64;
        while time < 6000 * frame as u64 {
            while arrival_index < arrivals.len() && arrivals[arrival_index].0 <= time {
                let frame_index = arrivals[arrival_index].1;
                fifo.push(&[(0..frame).map(|sample_index| (frame_index * frame + sample_index) as f64 + 1.0).collect()]);
                arrival_index += 1;
            }
            let now = start + time;
            let due = writer.due(now, rate);
            if due >= 240 {
                let channels = fifo.take(due);
                let at = writer.place(now, due, rate);
                if let Some(expected) = next_at {
                    assert_eq!(at, expected, "the written positions are contiguous");
                }
                next_at = Some(at + due as u64);
                out.extend(channels[0].iter().copied());
            }
            time += 48;
        }
        assert_eq!(writer.slips, 0);
        assert_eq!(fifo.underruns, 0);
        assert_eq!(fifo.overruns, 0);
        // The audio comes out in order: silence while it fills, then sample 1, 2, 3 … without a gap.
        let audio: Vec<f64> = out.into_iter().skip_while(|sample| *sample == 0.0).collect();
        assert!(audio.len() > 100 * frame);
        for (sample_index, sample) in audio.iter().enumerate() {
            assert_eq!(*sample, sample_index as f64 + 1.0);
        }
    }

    /// Why: an empty buffer gives silence and counts one underrun; then it fills to its target again.
    #[test]
    fn underrun_counts_once_and_refills() {
        let mut fifo = Fifo::new(2, 48000);
        fifo.push(&[vec![0.5; 2400], vec![0.5; 2400]]);
        assert_eq!(fifo.take(240)[0], vec![0.0; 240]);
        fifo.push(&[vec![0.5; 2400], vec![0.5; 2400]]);
        assert_eq!(fifo.take(240)[1], vec![0.5; 240]);
        let rest = fifo.take(5000);
        assert_eq!(rest[0][4559], 0.5);
        assert_eq!(rest[0][4560], 0.0);
        assert_eq!(fifo.underruns, 1);
        assert_eq!(fifo.take(240)[0], vec![0.0; 240]);
        assert_eq!(fifo.underruns, 1);
    }

    /// Why: a source faster than the clock fills the buffer; above its limit it drops back to its target.
    #[test]
    fn overrun_drops_to_target() {
        let mut fifo = Fifo::new(1, 48000);
        for _ in 0..20 {
            fifo.push(&[vec![0.1; 480]]);
        }
        assert_eq!(fifo.overruns, 1);
        assert_eq!(fifo.sample_count(), fifo.target() + 4 * 480);
    }
}
