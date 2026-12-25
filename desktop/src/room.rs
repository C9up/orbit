//! How much memory the GPU's buffers get: what the last frames needed, and some
//! to spare. vello alone gives them what its largest test scenes need
//! (vendor/vello/VENDORED.md).

use std::collections::VecDeque;

use vello::low_level::vello_encoding::{BumpAllocators, LineSoup, PathSegment, SegmentCount, Tile};
use vello::room::Usage;

/// Never fewer elements than this in a buffer: below, there is nothing to win.
const LEAST: u32 = 1 << 12;
/// What a first frame starts with. An ordinary screen fits.
const FIRST: u32 = 1 << 15;
/// Frames without need of it before room is given back.
const PATIENCE: u32 = 240;

const COUNTERS: usize = 7;

/// Of `BumpAllocators`, in the order it has them.
type Counts = [u32; COUNTERS];

/// Bytes per element, in the same order.
const BYTES: [usize; COUNTERS] = [
    size_of::<u32>(),
    size_of::<u32>(),
    size_of::<Tile>(),
    size_of::<SegmentCount>(),
    size_of::<PathSegment>(),
    size_of::<u32>(),
    size_of::<LineSoup>(),
];

const fn counts(of: &BumpAllocators) -> Counts {
    [
        of.binning,
        of.ptcl,
        of.tile,
        of.seg_counts,
        of.segments,
        of.blend,
        of.lines,
    ]
}

/// What to do after a frame's counts are known.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Drawn,
    /// It lacked room, and there is more now: draw it again.
    Again,
    /// It lacked room, and there is no more to give.
    TooLarge,
}

pub struct Room {
    now: Counts,
    most: Counts,
    /// The largest counts since `frames` began.
    peak: Counts,
    frames: u32,
    /// `now` is not what it was when `resized` was last asked.
    changed: bool,
    /// Frames the GPU has not answered for, with the room they had.
    pending: VecDeque<(Usage, Counts)>,
    /// A frame lacked it since `lacked` was last asked.
    lacked: bool,
}

impl Room {
    /// `binding`: the largest buffer the GPU lets a shader use, in bytes.
    pub fn new(binding: u64) -> Room {
        // Half of it: the tiles of the window and the scene's own data share
        // two of these buffers.
        let most = BYTES.map(|bytes| {
            let elements = (binding / 2 / bytes as u64).max(1).ilog2();
            1 << elements.min(27)
        });
        Room {
            now: most.map(|most: u32| most.min(FIRST)),
            most,
            peak: [0; COUNTERS],
            frames: 0,
            changed: false,
            pending: VecDeque::new(),
            lacked: false,
        }
    }

    pub const fn sizes(&self) -> BumpAllocators {
        let [binning, ptcl, tile, seg_counts, segments, blend, lines] = self.now;
        BumpAllocators {
            failed: 0,
            binning,
            ptcl,
            tile,
            seg_counts,
            segments,
            blend,
            lines,
        }
    }

    /// Since the last call: the buffers of the former sizes are of no use.
    pub fn resized(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Whether a frame has to be drawn again since the last call: with several
    /// windows, it may not be that of the one that asks.
    pub fn lacked(&mut self) -> bool {
        std::mem::take(&mut self.lacked)
    }

    pub fn sent(&mut self, usage: Option<Usage>) {
        self.pending.extend(usage.map(|usage| (usage, self.now)));
    }

    /// Takes in what the GPU has answered. The outcome is that of the last
    /// frame it did; `None` while it has answered for none.
    pub fn collect(&mut self) -> Option<Outcome> {
        let mut last = None;
        while self
            .pending
            .front()
            .is_some_and(|(usage, _)| usage.is_ready())
        {
            let (usage, had) = self.pending.pop_front()?;
            if let Some(used) = usage.read() {
                let before = self.now;
                last = Some(self.learn(&counts(&used), used.failed != 0, &had));
                self.lacked |= last == Some(Outcome::Again);
                self.changed |= self.now != before;
            }
        }
        last
    }

    /// The size for `need` elements: a quarter to spare, by powers of two, so
    /// that a scene that varies a little keeps its buffers.
    fn fit(&self, need: &Counts) -> Counts {
        std::array::from_fn(|i| {
            let spare = need[i].saturating_add(need[i] / 4).min(1 << 31);
            spare
                .next_power_of_two()
                .clamp(LEAST, self.most[i].max(LEAST))
        })
    }

    fn learn(&mut self, used: &Counts, failed: bool, had: &Counts) -> Outcome {
        for (peak, used) in self.peak.iter_mut().zip(used) {
            *peak = (*peak).max(*used);
        }
        if failed {
            let fit = self.fit(used);
            let before = self.now;
            for (now, fit) in self.now.iter_mut().zip(fit) {
                *now = (*now).max(fit);
            }
            // What it lacked is not in the counts: more of everything.
            if self.now == before && *had == before {
                for (now, most) in self.now.iter_mut().zip(self.most) {
                    *now = now.saturating_mul(2).min(most.max(LEAST));
                }
            }
            self.frames = 0;
            return if self.now == *had {
                Outcome::TooLarge
            } else {
                Outcome::Again
            };
        }
        self.frames += 1;
        if self.frames >= PATIENCE {
            let fit = self.fit(&self.peak);
            // By half is not worth new buffers.
            for (now, fit) in self.now.iter_mut().zip(fit) {
                if fit <= *now / 4 {
                    *now = fit;
                }
            }
            self.peak = [0; COUNTERS];
            self.frames = 0;
        }
        Outcome::Drawn
    }
}

#[cfg(test)]
mod tests;
