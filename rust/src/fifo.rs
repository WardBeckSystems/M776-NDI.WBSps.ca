// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receive buffer of an NDI receiver: the NDI frames go in when they arrive; the pacing loop (rx.rs) takes the
//! samples out on the clock.
//!
//! Why a separate file: to absorb the network's jitter is one job, apart from the receiver thread (rx.rs). Before
//! NDI.WBSps.ca#2 the receiver wrote each frame into the ring when it arrived, so the network's jitter went into the
//! ring.

use std::collections::VecDeque;

/// The jitter that the buffer absorbs: 40 ms more than the largest frame.
///
/// Why: a frame can come up to 15 ms early or late on a busy network (±15 ms = 30 ms of swing), and the pacing loop
/// takes the samples in 5 ms steps. 40 ms holds both.
pub(crate) const JITTER_S: f64 = 0.040;

/// The buffer above its target that the receiver keeps before it drops the oldest samples: 100 ms.
///
/// Why: a source whose clock is faster than the Tap's fills the buffer slowly. Without a limit, the delay grows.
pub(crate) const HEADROOM_S: f64 = 0.100;

/// The samples of one NDI receiver between the network and the ring, with its underruns and overruns.
///
/// Why: the pacing loop writes `rate` samples each second on the TAI clock, whatever the network does. The buffer
/// gives it the samples, or silence when it is empty.
pub(crate) struct Fifo {
    chans: Vec<VecDeque<f64>>,
    rate: u32,
    /// The largest frame seen, in samples. The target is this plus `JITTER_S`.
    frame: usize,
    /// True after the buffer filled to its target; false again when it goes empty.
    primed: bool,
    /// The number of times the buffer went empty while audio came (the pacing loop wrote silence).
    pub(crate) underruns: u64,
    /// The number of times the buffer went above its limit (the oldest samples were dropped).
    pub(crate) overruns: u64,
}

impl Fifo {
    /// Makes an empty buffer of `ch` channels at `rate` Hz.
    ///
    /// Why: each format of the source (width, rate) has its own buffer; a change makes a new one.
    pub(crate) fn new(ch: usize, rate: u32) -> Self {
        Fifo { chans: vec![VecDeque::new(); ch], rate, frame: 0, primed: false, underruns: 0, overruns: 0 }
    }

    /// Gives the level that the buffer fills to before it gives audio: the largest frame plus `JITTER_S`.
    ///
    /// Why: a source that sends large frames (one for each video frame) needs a buffer larger than one frame.
    pub(crate) fn target(&self) -> usize {
        self.frame + (self.rate as f64 * JITTER_S) as usize
    }

    /// Gives the number of samples in the buffer (each channel).
    ///
    /// Why: GET /api/ndi gives it as `.rx[n].buffer_ms`.
    pub(crate) fn len(&self) -> usize {
        self.chans.first().map_or(0, VecDeque::len)
    }

    /// Puts one frame into the buffer. A buffer above its target plus `HEADROOM_S` drops its oldest samples down to
    /// the target (one overrun).
    ///
    /// Why: the receiver thread calls this when a frame arrives; it never writes the ring itself.
    pub(crate) fn push(&mut self, frame: &[Vec<f64>]) {
        let n = frame.iter().map(Vec::len).min().unwrap_or(0);
        if frame.len() != self.chans.len() || n == 0 {
            return;
        }
        self.frame = self.frame.max(n).min(self.rate as usize / 10);
        for (q, c) in self.chans.iter_mut().zip(frame) {
            q.extend(&c[..n]);
        }
        let limit = self.target() + (self.rate as f64 * HEADROOM_S) as usize;
        if self.len() > limit {
            let drop = self.len() - self.target();
            for q in &mut self.chans {
                q.drain(..drop);
            }
            self.overruns += 1;
        }
    }

    /// Takes `n` samples of each channel. Until the buffer fills to its target, it gives silence. When it has fewer
    /// than `n`, it gives what it has and silence after that (one underrun), and fills to its target again.
    ///
    /// Why: the pacing loop must write exactly `n` samples each tick, so that the ring moves on the clock.
    pub(crate) fn take(&mut self, n: usize) -> Vec<Vec<f64>> {
        if !self.primed && self.len() >= self.target() && self.len() > 0 {
            self.primed = true;
        }
        let k = if self.primed { self.len().min(n) } else { 0 };
        if self.primed && k < n {
            self.underruns += 1;
            self.primed = false;
        }
        self.chans
            .iter_mut()
            .map(|q| {
                let mut v: Vec<f64> = q.drain(..k).collect();
                v.resize(n, 0.0);
                v
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wbs_mxl::ClockedWriter;

    /// A small random number generator (a linear congruential generator), so that the test is the same each run.
    ///
    /// Why: the test needs jitter that looks random, without a dependency.
    struct Lcg(u64);
    impl Lcg {
        /// Gives a number from −1.0 to 1.0. Why: the jitter of one frame, as a fraction of its maximum.
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        }
    }

    /// Why: frames of 5 ms that arrive with ±15 ms of jitter must go into the ring without a gap, a drop or a
    /// slip, in their order (NDI.WBSps.ca#2).
    #[test]
    fn jitter_is_absorbed() {
        let rate = 48000u32;
        let frame = 240usize;
        let mut rng = Lcg(7);
        // The arrival times (in samples) of 6000 frames (30 s): the network's delay swings from 0 to 30 ms and back
        // each 300 ms (±15 ms around its mean), with ±1 ms of noise; the frames stay in order (NDI runs on TCP).
        let mut last = 0u64;
        let arrivals: Vec<(u64, usize)> = (0..6000)
            .map(|j| {
                let phase = (j * frame) % 14400;
                let delay = if phase < 7200 { phase } else { 14400 - phase } as f64 * 0.2;
                let t = 10_000.0 + (j * frame) as f64 + delay + rng.next() * 48.0;
                last = last.max(t as u64);
                (last, j)
            })
            .collect();
        let mut fifo = Fifo::new(1, rate);
        let mut w = ClockedWriter::default();
        let mut next_at = None;
        let mut out = Vec::new();
        let mut a = 0;
        let start = 1_000_000_000u64;
        // The pacing loop: each 1 ms the frames that arrived go in; each 5 ms (240 samples) the due samples go out.
        let mut t = 0u64;
        while t < 6000 * frame as u64 {
            while a < arrivals.len() && arrivals[a].0 <= t {
                let j = arrivals[a].1;
                fifo.push(&[(0..frame).map(|i| (j * frame + i) as f64 + 1.0).collect()]);
                a += 1;
            }
            let now = start + t;
            let n = w.due(now, rate);
            if n >= 240 {
                let chans = fifo.take(n);
                let at = w.place(now, n, rate);
                if let Some(p) = next_at {
                    assert_eq!(at, p, "the written positions are contiguous");
                }
                next_at = Some(at + n as u64);
                out.extend(chans[0].iter().copied());
            }
            t += 48;
        }
        assert_eq!(w.slips, 0);
        assert_eq!(fifo.underruns, 0);
        assert_eq!(fifo.overruns, 0);
        // The audio comes out in order: silence while it fills, then sample 1, 2, 3 … without a gap.
        let audio: Vec<f64> = out.into_iter().skip_while(|v| *v == 0.0).collect();
        assert!(audio.len() > 100 * frame);
        for (i, v) in audio.iter().enumerate() {
            assert_eq!(*v, i as f64 + 1.0);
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
        assert_eq!(fifo.len(), fifo.target() + 4 * 480);
    }
}
