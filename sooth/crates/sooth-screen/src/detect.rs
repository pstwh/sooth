use std::collections::VecDeque;
use std::time::Duration;

use crate::frame::{THUMB_HEIGHT, THUMB_WIDTH, Thumb};

pub const GRID_COLUMNS: usize = 16;
pub const GRID_ROWS: usize = 9;
const TILES: usize = GRID_COLUMNS * GRID_ROWS;
const TILE_WIDTH: usize = THUMB_WIDTH / GRID_COLUMNS;
const TILE_HEIGHT: usize = THUMB_HEIGHT / GRID_ROWS;

#[derive(Clone, Debug)]
pub struct Tuning {
    pub pixel_delta: u8,
    pub tile_pixels: usize,
    pub busy_hits: u32,
    pub mask_hold_samples: u64,
    pub sweep_ratio: f32,
    pub change_ratio: f32,
    pub min_changed_tiles: usize,
    pub confirm_samples: u32,
    pub warmup_samples: u64,
    pub min_gap: Duration,
    pub max_per_hour: usize,
    pub remembered: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            pixel_delta: 10,
            tile_pixels: 4,
            busy_hits: 3,
            mask_hold_samples: 5,
            sweep_ratio: 0.5,
            change_ratio: 0.05,
            min_changed_tiles: 3,
            confirm_samples: 2,
            warmup_samples: 4,
            min_gap: Duration::from_secs(6),
            max_per_hour: 600,
            remembered: 64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Keep,
    Settling,
    Unchanged,
    Duplicate,
    RateLimited,
}

pub struct Detector {
    tuning: Tuning,
    samples: u64,
    calm_samples: u64,
    previous: Option<Thumb>,
    reference: Option<Thumb>,
    history: [u8; TILES],
    masked_until: [u64; TILES],
    pending: u32,
    quiet: u32,
    kept: VecDeque<Thumb>,
    saves: VecDeque<Duration>,
}

impl Default for Detector {
    fn default() -> Self {
        Self::new(Tuning::default())
    }
}

fn tile_changed(a: &Thumb, b: &Thumb, tile: usize, tuning: &Tuning) -> bool {
    let x0 = (tile % GRID_COLUMNS) * TILE_WIDTH;
    let y0 = (tile / GRID_COLUMNS) * TILE_HEIGHT;
    let mut changed = 0;
    for y in y0..y0 + TILE_HEIGHT {
        let row = y * THUMB_WIDTH;
        for x in x0..x0 + TILE_WIDTH {
            if a.luma[row + x].abs_diff(b.luma[row + x]) > tuning.pixel_delta {
                changed += 1;
                if changed >= tuning.tile_pixels {
                    return true;
                }
            }
        }
    }
    false
}

impl Detector {
    pub fn new(tuning: Tuning) -> Self {
        Self {
            tuning,
            samples: 0,
            calm_samples: 0,
            previous: None,
            reference: None,
            history: [0; TILES],
            masked_until: [0; TILES],
            pending: 0,
            quiet: 0,
            kept: VecDeque::new(),
            saves: VecDeque::new(),
        }
    }

    fn masked(&self, tile: usize) -> bool {
        self.masked_until[tile] > self.calm_samples
    }

    fn changed_static_tiles(&self, a: &Thumb, b: &Thumb) -> usize {
        (0..TILES)
            .filter(|&tile| !self.masked(tile) && tile_changed(a, b, tile, &self.tuning))
            .count()
    }

    pub fn masked_tiles(&self) -> usize {
        (0..TILES).filter(|&tile| self.masked(tile)).count()
    }

    fn learn(&mut self, thumb: &Thumb) {
        let changed: Vec<bool> = (0..TILES)
            .map(|tile| {
                self.previous
                    .as_ref()
                    .is_some_and(|previous| tile_changed(previous, thumb, tile, &self.tuning))
            })
            .collect();
        let moving = changed.iter().filter(|&&changed| changed).count();
        let sweeping = moving as f32 > self.tuning.sweep_ratio * TILES as f32;
        if !sweeping {
            self.calm_samples += 1;
            for (tile, &tile_moved) in changed.iter().enumerate() {
                self.history[tile] = (self.history[tile] << 1) | tile_moved as u8;
                if self.history[tile].count_ones() >= self.tuning.busy_hits {
                    self.masked_until[tile] = self.calm_samples + self.tuning.mask_hold_samples;
                }
            }
        }
        let moved_outside_masks = changed
            .iter()
            .enumerate()
            .any(|(tile, &tile_moved)| tile_moved && !self.masked(tile));
        self.quiet = if moved_outside_masks { 0 } else { self.quiet + 1 };
        self.previous = Some(thumb.clone());
    }

    fn rate_limited(&mut self, now: Duration) -> bool {
        if self
            .saves
            .back()
            .is_some_and(|last| now.saturating_sub(*last) < self.tuning.min_gap)
        {
            return true;
        }
        while self
            .saves
            .front()
            .is_some_and(|first| now.saturating_sub(*first) >= Duration::from_secs(3600))
        {
            self.saves.pop_front();
        }
        self.saves.len() >= self.tuning.max_per_hour
    }

    pub fn observe(&mut self, now: Duration, thumb: &Thumb) -> Verdict {
        self.samples += 1;
        self.learn(thumb);
        let settled = self.quiet >= self.tuning.confirm_samples;
        let static_tiles = TILES - self.masked_tiles();
        let threshold = if settled {
            self.tuning.min_changed_tiles
        } else {
            self.tuning
                .min_changed_tiles
                .max((self.tuning.change_ratio * static_tiles as f32).ceil() as usize)
        };
        let differs = self
            .reference
            .as_ref()
            .is_none_or(|reference| self.changed_static_tiles(reference, thumb) >= threshold);
        if !differs {
            self.pending = 0;
            return Verdict::Unchanged;
        }
        self.pending += 1;
        if self.samples < self.tuning.warmup_samples || (self.pending < self.tuning.confirm_samples && !settled) {
            return Verdict::Settling;
        }
        if self
            .kept
            .iter()
            .any(|kept| self.changed_static_tiles(kept, thumb) < threshold)
        {
            self.reference = Some(thumb.clone());
            self.pending = 0;
            return Verdict::Duplicate;
        }
        if self.rate_limited(now) {
            return Verdict::RateLimited;
        }
        self.reference = Some(thumb.clone());
        self.kept.push_back(thumb.clone());
        if self.kept.len() > self.tuning.remembered {
            self.kept.pop_front();
        }
        self.saves.push_back(now);
        self.pending = 0;
        Verdict::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_secs(2);

    struct Run {
        detector: Detector,
        now: Duration,
        kept: Vec<usize>,
        sample: usize,
    }

    impl Run {
        fn new() -> Self {
            Self {
                detector: Detector::default(),
                now: Duration::ZERO,
                kept: Vec::new(),
                sample: 0,
            }
        }

        fn feed(&mut self, thumb: &Thumb) -> Verdict {
            let verdict = self.detector.observe(self.now, thumb);
            if verdict == Verdict::Keep {
                self.kept.push(self.sample);
            }
            self.now += STEP;
            self.sample += 1;
            verdict
        }

        fn hold(&mut self, thumb: &Thumb, samples: usize) {
            for _ in 0..samples {
                self.feed(thumb);
            }
        }
    }

    fn assert_spaced(kept: &[usize]) {
        for pair in kept.windows(2) {
            assert!(pair[1] - pair[0] >= 3, "{kept:?}");
        }
    }

    fn slide(seed: u8) -> Thumb {
        let mut thumb = Thumb::filled(30);
        thumb.fill_rect(16, 10, 224, 20, 200);
        for line in 0..5 {
            let width = 40 + ((seed as usize * 37 + line * 53) % 160);
            thumb.fill_rect(24, 40 + line * 18, width, 8, 100 + (seed as usize * 41 % 140) as u8);
        }
        thumb
    }

    fn with_webcam(mut thumb: Thumb, frame: usize) -> Thumb {
        for y in 0..48 {
            for x in 0..64 {
                let value = ((x * 7 + y * 13 + frame * 101) % 251) as u8;
                thumb.luma[(96 + y) * THUMB_WIDTH + 192 + x] = value;
            }
        }
        thumb
    }

    #[test]
    fn static_screen_is_kept_once() {
        let mut run = Run::new();
        run.hold(&slide(1), 100);
        assert_eq!(run.kept, vec![3]);
    }

    #[test]
    fn every_lingering_slide_is_kept() {
        let mut run = Run::new();
        for seed in 1..=6 {
            run.hold(&slide(seed), 15);
        }
        assert_eq!(run.kept.len(), 6);
    }

    #[test]
    fn transient_change_is_ignored() {
        let mut run = Run::new();
        run.hold(&slide(1), 10);
        run.feed(&slide(2));
        run.hold(&slide(1), 20);
        assert_eq!(run.kept.len(), 1);
    }

    #[test]
    fn webcam_tiles_never_trigger_saves() {
        let mut run = Run::new();
        let base = slide(1);
        for frame in 0..300 {
            run.feed(&with_webcam(base.clone(), frame));
        }
        assert_eq!(run.kept.len(), 1);
        assert!(run.detector.masked_tiles() >= 12);
    }

    #[test]
    fn slide_changes_are_seen_next_to_a_webcam() {
        let mut run = Run::new();
        let mut frame = 0;
        for seed in 1..=4 {
            for _ in 0..20 {
                run.feed(&with_webcam(slide(seed), frame));
                frame += 1;
            }
        }
        assert_eq!(run.kept.len(), 4);
    }

    #[test]
    fn revisited_slide_is_not_kept_again() {
        let mut run = Run::new();
        run.hold(&slide(1), 15);
        run.hold(&slide(2), 15);
        run.hold(&slide(1), 15);
        assert_eq!(run.kept.len(), 2);
        assert_eq!(run.feed(&slide(1)), Verdict::Unchanged);
    }

    fn scrolled(offset: usize) -> Thumb {
        let mut thumb = Thumb::filled(30);
        for line in 0..9 {
            thumb.fill_rect(24, (line * 16 + offset * 5) % 140, 200, 6, 190);
        }
        thumb
    }

    #[test]
    fn scrolling_is_sampled_and_the_final_page_kept() {
        let mut run = Run::new();
        run.hold(&slide(1), 10);
        for offset in 0..12 {
            run.feed(&scrolled(offset));
        }
        let settled = {
            let mut thumb = Thumb::filled(30);
            thumb.fill_rect(24, 20, 200, 90, 120);
            thumb
        };
        run.hold(&settled, 60);
        assert_eq!(run.kept.last(), Some(&23));
        assert_spaced(&run.kept);
    }

    #[test]
    fn browsing_with_short_pauses_keeps_every_page() {
        let mut run = Run::new();
        let mut frame = 0;
        for _ in 0..10 {
            run.feed(&with_webcam(slide(1), frame));
            frame += 1;
        }
        for seed in 2..=9 {
            for offset in 0..3 {
                run.feed(&with_webcam(scrolled(offset + seed as usize), frame));
                frame += 1;
            }
            for _ in 0..4 {
                run.feed(&with_webcam(slide(seed), frame));
                frame += 1;
            }
        }
        for seed in 2..=9 {
            let dwell = 10 + (seed - 2) * 7 + 3;
            assert!(
                run.kept.iter().any(|&kept| (dwell..dwell + 4).contains(&kept)),
                "page {seed} missing in {:?}",
                run.kept
            );
        }
        assert_spaced(&run.kept);
    }

    #[test]
    fn typed_text_is_kept_after_typing_stops() {
        let mut run = Run::new();
        let mut page = slide(1);
        run.hold(&page, 10);
        for stroke in 0..40 {
            let line = stroke / 13;
            let column = stroke % 13;
            page.fill_rect(24 + column * 16, 120 + line * 6, 12, 4, 230);
            run.feed(&page);
        }
        let typing_ended = run.sample;
        run.hold(&page, 30);
        assert!(run.kept.last().unwrap() - typing_ended <= 2, "{:?}", run.kept);
        assert_spaced(&run.kept);
    }

    #[test]
    fn continuous_change_is_sampled_every_six_seconds() {
        let mut run = Run::new();
        run.hold(&slide(1), 10);
        for offset in 0..150 {
            run.feed(&scrolled(offset * 3));
        }
        assert!(run.kept.len() >= 20, "{:?}", run.kept);
        assert_spaced(&run.kept);
    }

    #[test]
    fn full_screen_video_is_capped_at_ten_per_minute() {
        let mut run = Run::new();
        for frame in 0..200 {
            let mut thumb = Thumb::filled(0);
            for (index, value) in thumb.luma.iter_mut().enumerate() {
                *value = ((index * 31 + frame * 97) % 253) as u8;
            }
            thumb.fill_rect(0, 0, THUMB_WIDTH, 16, 40);
            run.feed(&thumb);
        }
        assert_eq!(run.kept.len(), 66);
        assert_spaced(&run.kept);
    }

    #[test]
    fn small_clock_update_is_not_a_new_frame() {
        let mut run = Run::new();
        let base = slide(1);
        for minute in 0..40 {
            let mut thumb = base.clone();
            thumb.fill_rect(240, 136, 12, 6, (minute * 37 % 200) as u8 + 40);
            run.hold(&thumb, 3);
        }
        assert_eq!(run.kept.len(), 1);
    }

    #[test]
    fn rapid_flipping_respects_the_gap_and_hourly_cap() {
        let mut detector = Detector::new(Tuning {
            max_per_hour: 5,
            ..Tuning::default()
        });
        let mut now = Duration::ZERO;
        let mut kept = 0;
        for seed in 1..=40u8 {
            for _ in 0..4 {
                if detector.observe(now, &slide(seed)) == Verdict::Keep {
                    kept += 1;
                }
                now += STEP;
            }
        }
        assert_eq!(kept, 5);
    }
}
