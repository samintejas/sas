//! How far an editor that shows a whole region is zoomed into its time.

/// The stretch of a region an editor shows; by default all of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeZoom {
    /// How many times larger than the whole region.
    k: f64,
    /// The region time at the left edge, in ticks.
    from: f64,
}

/// The closest zoom.
const MAX: f64 = 64.0;

impl Default for TimeZoom {
    fn default() -> TimeZoom {
        TimeZoom { k: 1.0, from: 0.0 }
    }
}

impl TimeZoom {
    /// Whether the whole region shows.
    pub fn fits(&self) -> bool {
        self.k <= 1.0
    }

    /// Where region time `t` lies across a region `len` long, 0 at the left
    /// edge and 1 at the right.
    pub fn pos(&self, t: f64, len: f64) -> f64 {
        (t - self.from) / len * self.k
    }

    /// The region time at `pos`.
    pub fn time(&self, pos: f64, len: f64) -> f64 {
        self.from + pos * len / self.k
    }

    /// Zoomed by `k`, with the time at `pos` staying where it is.
    pub fn zoomed(&self, k: f64, pos: f64, len: f64) -> TimeZoom {
        let at = self.time(pos, len);
        let k = (self.k * k).clamp(1.0, MAX);
        TimeZoom { k, from: at - pos * len / k }.held(len)
    }

    /// Scrolled later by `by` of what shows.
    pub fn scrolled(&self, by: f64, len: f64) -> TimeZoom {
        TimeZoom { from: self.time(by, len), ..*self }.held(len)
    }

    /// Nothing from outside the region shows.
    fn held(self, len: f64) -> TimeZoom {
        TimeZoom { from: self.from.min(len - len / self.k).max(0.0), ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooms_about_a_time_and_stays_inside_the_region() {
        let len = 3840.0;
        let all = TimeZoom::default();
        let z = all.zoomed(4.0, 0.25, len);
        assert!(!z.fits() && (z.time(0.25, len) - 960.0).abs() < 1e-6);
        assert!((z.pos(z.time(0.7, len), len) - 0.7).abs() < 1e-9);
        let end = z.scrolled(100.0, len);
        assert!((end.time(1.0, len) - len).abs() < 1e-6);
        assert_eq!(z.scrolled(-100.0, len).time(0.0, len), 0.0);
        assert_eq!(end.zoomed(0.01, 0.9, len), all);
    }
}
