//! Fan curve math: interpolation, input smoothing, hysteresis, ramp limiting.
//! Pure and hardware-free so it can be unit-tested.

/// Piecewise-linear curve over `(temp °C, percent)` points, sorted by temp.
/// Below the first point the first percent applies; above the last, the last.
#[derive(Debug, Clone)]
pub struct Curve {
    points: Vec<(f32, f32)>,
}

impl Curve {
    pub fn new(mut points: Vec<(f32, f32)>) -> Result<Self, String> {
        if points.is_empty() {
            return Err("curve needs at least one point".into());
        }
        for &(t, p) in &points {
            if !t.is_finite() || !p.is_finite() {
                return Err("curve points must be finite numbers".into());
            }
            if !(0.0..=100.0).contains(&p) {
                return Err(format!("curve percent {p} outside 0..=100"));
            }
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        if points.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err("curve has two points at the same temperature".into());
        }
        Ok(Self { points })
    }

    pub fn eval(&self, temp: f32) -> f32 {
        let pts = &self.points;
        if temp <= pts[0].0 {
            return pts[0].1;
        }
        for w in pts.windows(2) {
            let ((t0, p0), (t1, p1)) = (w[0], w[1]);
            if temp <= t1 {
                return p0 + (p1 - p0) * (temp - t0) / (t1 - t0);
            }
        }
        pts[pts.len() - 1].1
    }
}

/// Exponential moving average with a time constant, robust to uneven ticks.
#[derive(Debug, Clone)]
pub struct Ema {
    tau_s: f32,
    value: Option<f32>,
}

impl Ema {
    pub fn new(tau_s: f32) -> Self {
        Self { tau_s: tau_s.max(0.0), value: None }
    }

    pub fn update(&mut self, sample: f32, dt_s: f32) -> f32 {
        let v = match self.value {
            None => sample,
            Some(_) if self.tau_s == 0.0 => sample,
            Some(prev) => {
                let alpha = 1.0 - (-dt_s.max(0.0) / self.tau_s).exp();
                prev + alpha * (sample - prev)
            }
        };
        self.value = Some(v);
        v
    }

    pub fn reset(&mut self) {
        self.value = None;
    }
}

/// Turns a target percent into the percent actually sent, applying
/// hysteresis (on the temperature side) and a rate limit (on the output side).
#[derive(Debug, Clone)]
pub struct Governor {
    /// °C the temperature must fall before the output is allowed to drop.
    pub hysteresis_c: f32,
    /// Max increase per second, percent.
    pub ramp_up: f32,
    /// Max decrease per second, percent.
    pub ramp_down: f32,
    pub min: f32,
    pub max: f32,
    current: Option<f32>,
}

impl Governor {
    pub fn new(hysteresis_c: f32, ramp_up: f32, ramp_down: f32, min: f32, max: f32) -> Self {
        Self { hysteresis_c, ramp_up, ramp_down, min, max, current: None }
    }

    pub fn current(&self) -> Option<f32> {
        self.current
    }

    /// `eval(offset)` returns the curve target for `temp + offset`. Passing a
    /// closure lets hysteresis apply to every curve feeding the output.
    pub fn step(&mut self, eval: impl Fn(f32) -> f32, dt_s: f32) -> f32 {
        let up = eval(0.0).clamp(self.min, self.max);
        let Some(cur) = self.current else {
            self.current = Some(up);
            return up;
        };
        // After a failsafe (100%, above `max`), resume from inside the range.
        let cur = cur.clamp(self.min, self.max);
        let target = if up >= cur {
            up
        } else {
            // Drop only as far as the curve would allow if it were
            // `hysteresis` degrees hotter: small dips hold the current speed.
            eval(self.hysteresis_c).clamp(self.min, self.max).min(cur)
        };
        let dt = dt_s.max(0.0);
        let next = if target > cur {
            (cur + self.ramp_up * dt).min(target)
        } else {
            (cur - self.ramp_down * dt).max(target)
        };
        self.current = Some(next);
        next
    }

    /// Jump straight to a value (failsafe), bypassing ramps.
    pub fn force(&mut self, value: f32) -> f32 {
        let v = value.clamp(self.min, self.max);
        self.current = Some(v);
        v
    }

    /// Sensor lost: full speed now, ignoring ramps and `max`.
    pub fn failsafe(&mut self) -> f32 {
        self.current = Some(100.0);
        100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve() -> Curve {
        Curve::new(vec![(30.0, 20.0), (40.0, 60.0), (50.0, 100.0)]).unwrap()
    }

    #[test]
    fn interpolates_and_clamps_ends() {
        let c = curve();
        assert_eq!(c.eval(10.0), 20.0);
        assert_eq!(c.eval(30.0), 20.0);
        assert_eq!(c.eval(35.0), 40.0);
        assert_eq!(c.eval(45.0), 80.0);
        assert_eq!(c.eval(90.0), 100.0);
    }

    #[test]
    fn sorts_points_and_rejects_bad_input() {
        let c = Curve::new(vec![(50.0, 100.0), (30.0, 20.0)]).unwrap();
        assert_eq!(c.eval(40.0), 60.0);
        assert!(Curve::new(vec![]).is_err());
        assert!(Curve::new(vec![(30.0, 120.0)]).is_err());
        assert!(Curve::new(vec![(30.0, 10.0), (30.0, 20.0)]).is_err());
        assert!(Curve::new(vec![(f32::NAN, 10.0)]).is_err());
    }

    #[test]
    fn ema_converges_and_first_sample_passes_through() {
        let mut e = Ema::new(2.0);
        assert_eq!(e.update(50.0, 1.0), 50.0);
        let mut v = 0.0;
        for _ in 0..30 {
            v = e.update(80.0, 1.0);
        }
        assert!((v - 80.0).abs() < 0.1);
        let mut zero = Ema::new(0.0);
        zero.update(10.0, 1.0);
        assert_eq!(zero.update(70.0, 1.0), 70.0);
    }

    #[test]
    fn governor_ramps_up_and_down_at_limits() {
        let c = curve();
        let mut g = Governor::new(0.0, 10.0, 2.0, 0.0, 100.0);
        assert_eq!(g.step(|o| c.eval(30.0 + o), 1.0), 20.0); // first value: no ramp
        assert_eq!(g.step(|o| c.eval(50.0 + o), 1.0), 30.0); // +10/s
        assert_eq!(g.step(|o| c.eval(50.0 + o), 1.0), 40.0);
        assert_eq!(g.step(|o| c.eval(30.0 + o), 1.0), 38.0); // -2/s
    }

    #[test]
    fn governor_hysteresis_holds_until_temp_drops_enough() {
        let c = curve();
        let mut g = Governor::new(2.0, 100.0, 100.0, 0.0, 100.0);
        assert_eq!(g.step(|o| c.eval(40.0 + o), 1.0), 60.0);
        // 1 °C cooler: curve(39+2)=64 ≥ 60 → hold.
        assert_eq!(g.step(|o| c.eval(39.0 + o), 1.0), 60.0);
        // 3 °C cooler: curve(37+2)=56 → drop to 56 (not all the way to 48).
        assert_eq!(g.step(|o| c.eval(37.0 + o), 1.0), 56.0);
        // Warming rises immediately, no hysteresis on the way up.
        assert_eq!(g.step(|o| c.eval(38.0 + o), 1.0), 56.0);
        assert_eq!(g.step(|o| c.eval(40.0 + o), 1.0), 60.0);
    }

    #[test]
    fn governor_respects_min_max_and_force() {
        let c = curve();
        let mut g = Governor::new(0.0, 100.0, 100.0, 30.0, 90.0);
        assert_eq!(g.step(|o| c.eval(0.0 + o), 1.0), 30.0);
        assert_eq!(g.step(|o| c.eval(99.0 + o), 1.0), 90.0);
        assert_eq!(g.force(100.0), 90.0);
    }

    #[test]
    fn failsafe_ignores_ramp_and_max() {
        let mut g = Governor::new(0.0, 1.0, 1.0, 20.0, 60.0);
        g.force(30.0);
        assert_eq!(g.failsafe(), 100.0);
        assert_eq!(g.current(), Some(100.0));
        // Recovery resumes from max (60), then ramps down at 1 %/s.
        let c = Curve::new(vec![(0.0, 30.0)]).unwrap();
        assert_eq!(g.step(|o| c.eval(0.0 + o), 1.0), 59.0);
    }
}
