use std::time::Duration;

pub mod spacing {
    pub const S2: f32 = 2.0;
    pub const S4: f32 = 4.0;
    pub const S6: f32 = 6.0;
    pub const S8: f32 = 8.0;
    pub const S12: f32 = 12.0;
    pub const S16: f32 = 16.0;
    pub const S20: f32 = 20.0;
    pub const S24: f32 = 24.0;
    pub const S32: f32 = 32.0;
    pub const S40: f32 = 40.0;
}

pub mod radius {
    pub const CHIP: f32 = 3.0;
    pub const CONTROL: f32 = 5.0;
    pub const MENU: f32 = 8.0;
    pub const MODAL: f32 = 12.0;
}

pub mod size {
    pub const HAIRLINE: f32 = 1.0;
    pub const FOCUS_RING: f32 = 2.0;
    pub const TAB_STRIP: f32 = 36.0;
    pub const LIST_ROW: f32 = 44.0;
    pub const PANE_HEADER: f32 = 28.0;
    pub const CONTROL_SM: f32 = 24.0;
    pub const CONTROL_MD: f32 = 28.0;
    pub const ICON: f32 = 16.0;
    pub const EDITOR_PADDING_X: f32 = 12.0;
    pub const EDITOR_PADDING_Y: f32 = 10.0;
    pub const PANE_GUTTER: f32 = 1.0;
    pub const PANE_GUTTER_HIT: f32 = 6.0;
    pub const SCROLLBAR: f32 = 6.0;
    pub const SCROLLBAR_HOVER: f32 = 10.0;
    pub const SCROLLBAR_MIN_THUMB: f32 = 24.0;
    pub const SIDEBAR_MIN: f32 = 240.0;
    pub const SIDEBAR_MAX: f32 = 520.0;
    pub const SIDEBAR_DEFAULT: f32 = 300.0;
    pub const MENU_MIN_WIDTH: f32 = 180.0;
    pub const MODAL_WIDTH: f32 = 440.0;
    pub const TOAST_WIDTH: f32 = 320.0;
}

pub mod font_size {
    pub const XS: f32 = 10.0;
    pub const SM: f32 = 11.0;
    pub const BASE: f32 = 12.0;
    pub const MD: f32 = 13.0;
    pub const LG: f32 = 14.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 20.0;
}

pub mod font_weight {
    pub const REGULAR: f32 = 400.0;
    pub const MEDIUM: f32 = 500.0;
    pub const SEMIBOLD: f32 = 600.0;
}

pub mod terminal_font {
    pub const FAMILY: &str = "JetBrains Mono";
    pub const SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 1.25;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Quick,
    Medium,
    Slow,
}

impl Motion {
    /// Returns the duration of the motion step, or zero under Reduce Motion.
    ///
    /// # Arguments
    /// * `reduce_motion` - Whether the system asks to reduce motion.
    ///
    /// # Returns
    /// 90, 150 or 220 ms, or zero.
    pub fn duration(self, reduce_motion: bool) -> Duration {
        if reduce_motion {
            return Duration::ZERO;
        }
        Duration::from_millis(match self {
            Motion::Quick => 90,
            Motion::Medium => 150,
            Motion::Slow => 220,
        })
    }
}

pub const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
pub const TOAST_LIFETIME: Duration = Duration::from_millis(4000);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicBezier {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl CubicBezier {
    pub const STANDARD: CubicBezier = CubicBezier {
        x1: 0.2,
        y1: 0.0,
        x2: 0.0,
        y2: 1.0,
    };
    pub const EXIT: CubicBezier = CubicBezier {
        x1: 0.4,
        y1: 0.0,
        x2: 1.0,
        y2: 1.0,
    };

    /// Evaluates the easing curve at a point in time.
    ///
    /// # Arguments
    /// * `progress` - Linear time progress in the 0..=1 range.
    ///
    /// # Returns
    /// The eased progress.
    pub fn ease(&self, progress: f32) -> f32 {
        let x = progress.clamp(0.0, 1.0);
        if x == 0.0 || x == 1.0 {
            return x;
        }
        let t = self.solve_t(x);
        bezier(t, self.y1, self.y2)
    }

    /// Finds the curve parameter whose x coordinate equals a target.
    ///
    /// # Arguments
    /// * `x` - The target x in the 0..=1 range.
    ///
    /// # Returns
    /// The curve parameter t.
    fn solve_t(&self, x: f32) -> f32 {
        let mut t = x;
        for _ in 0..8 {
            let error = bezier(t, self.x1, self.x2) - x;
            let slope = bezier_slope(t, self.x1, self.x2);
            if error.abs() < 1e-5 {
                return t;
            }
            if slope.abs() < 1e-6 {
                break;
            }
            t -= error / slope;
        }
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        t = x;
        for _ in 0..32 {
            let value = bezier(t, self.x1, self.x2);
            if (value - x).abs() < 1e-5 {
                break;
            }
            if value < x {
                low = t;
            } else {
                high = t;
            }
            t = (low + high) / 2.0;
        }
        t
    }
}

/// Evaluates one coordinate of a cubic Bézier anchored at 0 and 1.
///
/// # Arguments
/// * `t` - The curve parameter.
/// * `p1` - The first control point coordinate.
/// * `p2` - The second control point coordinate.
///
/// # Returns
/// The coordinate at t.
fn bezier(t: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
}

/// Evaluates the derivative of one coordinate of a cubic Bézier anchored at 0 and 1.
///
/// # Arguments
/// * `t` - The curve parameter.
/// * `p1` - The first control point coordinate.
/// * `p2` - The second control point coordinate.
///
/// # Returns
/// The derivative at t.
fn bezier_slope(t: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * p1 + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_and_monotonicity() {
        for curve in [CubicBezier::STANDARD, CubicBezier::EXIT] {
            assert_eq!(curve.ease(0.0), 0.0);
            assert_eq!(curve.ease(1.0), 1.0);
            let mut previous = 0.0;
            for step in 1..=100 {
                let value = curve.ease(step as f32 / 100.0);
                assert!(value + 1e-4 >= previous);
                previous = value;
            }
        }
    }

    #[test]
    fn standard_curve_decelerates() {
        assert!(CubicBezier::STANDARD.ease(0.5) > 0.75);
        assert!(CubicBezier::EXIT.ease(0.5) < 0.5);
    }

    #[test]
    fn reduce_motion_disables_durations() {
        assert_eq!(Motion::Slow.duration(false), Duration::from_millis(220));
        assert_eq!(Motion::Quick.duration(true), Duration::ZERO);
    }
}
