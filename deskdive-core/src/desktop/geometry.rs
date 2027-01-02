use super::{DesktopError, MonitorInfo, NormPoint, Rect};

/// Logical coordinates are local to one monitor. Dividing global offsets by a
/// monitor's scale would move the origin at every mixed-DPI boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct LogicalPoint {
    pub monitor_id: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone)]
pub struct CoordinateMapper {
    monitors: Vec<MonitorInfo>,
    desktop: Rect,
}

impl Rect {
    fn validate(self) -> Result<(), DesktopError> {
        if self.width == 0
            || self.height == 0
            || self.x.checked_add_unsigned(self.width - 1).is_none()
            || self.y.checked_add_unsigned(self.height - 1).is_none()
        {
            return Err(DesktopError::InvalidInput(format!("bounds {self:?}")));
        }
        Ok(())
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x.abs_diff(self.x) < self.width
            && y.abs_diff(self.y) < self.height
    }

    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn intersection(self, other: Rect) -> Option<Rect> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let x1 = i64::from(self.x).max(i64::from(other.x));
        let y1 = i64::from(self.y).max(i64::from(other.y));
        let x2 = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(other.x) + i64::from(other.width));
        let y2 = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(other.y) + i64::from(other.height));
        if x2 <= x1 || y2 <= y1 {
            return None;
        }
        Some(Rect {
            x: i32::try_from(x1).ok()?,
            y: i32::try_from(y1).ok()?,
            width: u32::try_from(x2 - x1).ok()?,
            height: u32::try_from(y2 - y1).ok()?,
        })
    }

    pub fn intersects(self, other: Rect) -> bool {
        self.intersection(other).is_some()
    }

    pub fn intersection_area(self, other: Rect) -> u64 {
        if self.is_empty() || other.is_empty() {
            return 0;
        }
        let x1 = i64::from(self.x).max(i64::from(other.x));
        let y1 = i64::from(self.y).max(i64::from(other.y));
        let x2 = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(other.x) + i64::from(other.width));
        let y2 = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(other.y) + i64::from(other.height));
        let w = (x2 - x1).max(0) as u64;
        let h = (y2 - y1).max(0) as u64;
        w.saturating_mul(h)
    }

    pub fn center(self) -> (i32, i32) {
        let cx = i64::from(self.x) + i64::from(self.width) / 2;
        let cy = i64::from(self.y) + i64::from(self.height) / 2;
        (
            cx.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            cy.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        )
    }
}

impl NormPoint {
    /// Map to integer pixel centers on the original capture, endpoints inclusive.
    pub fn to_pixel(self, bounds: Rect) -> Result<(i32, i32), DesktopError> {
        bounds.validate()?;
        if !(0.0..=1.0).contains(&self.x) || !(0.0..=1.0).contains(&self.y) {
            return Err(DesktopError::InvalidInput(format!("point {self:?}")));
        }
        let axis = |v: f64, start: i32, size: u32| {
            (f64::from(start) + (v * f64::from(size - 1)).round()) as i32
        };
        Ok((
            axis(self.x, bounds.x, bounds.width),
            axis(self.y, bounds.y, bounds.height),
        ))
    }

    pub fn from_pixel(bounds: Rect, x: i32, y: i32) -> Result<Self, DesktopError> {
        bounds.validate()?;
        if !bounds.contains(x, y) {
            return Err(DesktopError::InvalidInput(format!("pixel ({x}, {y})")));
        }
        Ok(Self {
            x: f64::from(x.abs_diff(bounds.x)) / f64::from((bounds.width - 1).max(1)),
            y: f64::from(y.abs_diff(bounds.y)) / f64::from((bounds.height - 1).max(1)),
        })
    }
}

impl CoordinateMapper {
    pub fn new(monitors: Vec<MonitorInfo>) -> Result<Self, DesktopError> {
        let first = monitors
            .first()
            .ok_or_else(|| DesktopError::Unavailable("monitors".into()))?;
        let mut x = first.bounds.x;
        let mut y = first.bounds.y;
        let mut right = x;
        let mut bottom = y;
        for (i, monitor) in monitors.iter().enumerate() {
            let b = monitor.bounds;
            b.validate()?;
            if !monitor.scale_factor.is_finite()
                || monitor.scale_factor <= 0.0
                || monitors[..i].iter().any(|other| other.id == monitor.id)
            {
                return Err(DesktopError::InvalidInput(format!("monitor {monitor:?}")));
            }
            x = x.min(b.x);
            y = y.min(b.y);
            right = right.max(b.x.checked_add_unsigned(b.width - 1).unwrap());
            bottom = bottom.max(b.y.checked_add_unsigned(b.height - 1).unwrap());
        }
        let span = |a: i32, b: i32| {
            a.abs_diff(b)
                .checked_add(1)
                .ok_or_else(|| DesktopError::InvalidInput("desktop extent".into()))
        };
        Ok(Self {
            monitors,
            desktop: Rect {
                x,
                y,
                width: span(x, right)?,
                height: span(y, bottom)?,
            },
        })
    }

    fn monitor(&self, id: &str) -> Result<&MonitorInfo, DesktopError> {
        self.monitors
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| DesktopError::InvalidInput(format!("monitor {id}")))
    }

    pub fn bounds(&self, monitor_id: Option<&str>) -> Result<Rect, DesktopError> {
        match monitor_id {
            Some(id) => Ok(self.monitor(id)?.bounds),
            None => Ok(self.desktop),
        }
    }

    pub fn to_physical(
        &self,
        monitor_id: Option<&str>,
        point: NormPoint,
    ) -> Result<(i32, i32), DesktopError> {
        point.to_pixel(self.bounds(monitor_id)?)
    }

    pub fn to_normalized(
        &self,
        monitor_id: Option<&str>,
        x: i32,
        y: i32,
    ) -> Result<NormPoint, DesktopError> {
        NormPoint::from_pixel(self.bounds(monitor_id)?, x, y)
    }

    pub fn to_logical(
        &self,
        monitor_id: Option<&str>,
        point: NormPoint,
    ) -> Result<LogicalPoint, DesktopError> {
        let (x, y) = self.to_physical(monitor_id, point)?;
        let monitor = match monitor_id {
            Some(id) => self.monitor(id)?,
            None => self
                .monitors
                .iter()
                .find(|m| m.bounds.contains(x, y))
                .ok_or_else(|| DesktopError::InvalidInput(format!("display gap ({x}, {y})")))?,
        };
        Ok(LogicalPoint {
            monitor_id: monitor.id.clone(),
            x: f64::from(x.abs_diff(monitor.bounds.x)) / monitor.scale_factor,
            y: f64::from(y.abs_diff(monitor.bounds.y)) / monitor.scale_factor,
        })
    }

    pub fn from_logical(
        &self,
        monitor_id: Option<&str>,
        point: &LogicalPoint,
    ) -> Result<NormPoint, DesktopError> {
        let m = self.monitor(&point.monitor_id)?;
        let axis = |v: f64, start: i32, size: u32| {
            let px = (v * m.scale_factor).round();
            if v < 0.0 || !(0.0..f64::from(size)).contains(&px) {
                return Err(DesktopError::InvalidInput(format!(
                    "logical point {point:?}"
                )));
            }
            Ok((f64::from(start) + px) as i32)
        };
        self.to_normalized(
            monitor_id,
            axis(point.x, m.bounds.x, m.bounds.width)?,
            axis(point.y, m.bounds.y, m.bounds.height)?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_pixel_axis_is_well_defined() {
        let b = Rect {
            x: -1,
            y: -2,
            width: 1,
            height: 1,
        };
        assert_eq!(NormPoint { x: 1.0, y: 1.0 }.to_pixel(b).unwrap(), (-1, -2));
        assert_eq!(
            NormPoint::from_pixel(b, -1, -2).unwrap(),
            NormPoint { x: 0.0, y: 0.0 }
        );
        assert!(
            NormPoint {
                x: f64::NAN,
                y: 0.5
            }
            .to_pixel(b)
            .is_err()
        );
        assert!(
            NormPoint { x: 0.0, y: 0.5 }
                .to_pixel(Rect { width: 0, ..b })
                .is_err()
        );
    }

    #[test]
    fn virtual_bounds_reject_overflow() {
        let monitor = |x: i32| MonitorInfo {
            id: x.to_string(),
            bounds: Rect {
                x,
                y: 0,
                width: 1,
                height: 1,
            },
            scale_factor: 1.0,
            primary: false,
        };
        assert!(CoordinateMapper::new(vec![monitor(i32::MIN), monitor(i32::MAX)]).is_err());
    }

    #[test]
    fn rect_intersection_and_center_handle_negative_origins_without_overflow() {
        let left = Rect {
            x: -2560,
            y: -1440,
            width: 2560,
            height: 1440,
        };
        let straddle = Rect {
            x: -500,
            y: -400,
            width: 1000,
            height: 800,
        };
        let empty = Rect {
            x: -100,
            y: -100,
            width: 0,
            height: 50,
        };
        let right = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };

        assert!(empty.is_empty());
        assert!(!left.is_empty());
        assert_eq!(left.center(), (-1280, -720));
        assert_eq!(right.center(), (960, 540));

        assert_eq!(
            left.intersection(straddle),
            Some(Rect {
                x: -500,
                y: -400,
                width: 500,
                height: 400,
            })
        );
        assert!(left.intersects(straddle));
        assert_eq!(left.intersection_area(straddle), 500 * 400);

        // Adjacent rectangles sharing only an edge do not intersect.
        assert_eq!(left.intersection(right), None);
        assert!(!left.intersects(right));
        assert_eq!(left.intersection_area(right), 0);

        // Empty rectangles never intersect.
        assert_eq!(left.intersection(empty), None);
        assert_eq!(left.intersection_area(empty), 0);

        // Extreme coordinates near i32::MAX / i32::MIN must not overflow.
        let far_pos = Rect {
            x: i32::MAX - 10,
            y: i32::MAX - 10,
            width: 100,
            height: 100,
        };
        let far_pos2 = Rect {
            x: i32::MAX - 5,
            y: i32::MAX - 5,
            width: 100,
            height: 100,
        };
        assert_eq!(far_pos.intersection_area(far_pos2), 95 * 95);
        assert_eq!(far_pos.center(), (i32::MAX, i32::MAX));
    }
}
