/// Average the area covered by each output sample. Measuring both sample
/// periods in integer ticks keeps fractional ratios exact across callbacks.
pub(super) struct Converter {
    input_hz: u32,
    output_hz: u32,
    remaining: u32,
    sum: f64,
}

impl Converter {
    pub(super) fn new(input_hz: u32, output_hz: u32) -> Self {
        if input_hz == 0 || output_hz == 0 {
            return Self {
                input_hz: 0,
                output_hz: 0,
                remaining: 0,
                sum: 0.0,
            };
        }
        Self {
            input_hz,
            output_hz,
            remaining: input_hz,
            sum: 0.0,
        }
    }

    pub(super) fn push(&mut self, value: f32, mut emit: impl FnMut(f32)) {
        if self.input_hz == 0 || self.output_hz == 0 {
            return;
        }
        let mut ticks = self.output_hz;
        while ticks > 0 {
            let step = self.remaining.min(ticks);
            self.sum += f64::from(value) * f64::from(step);
            self.remaining -= step;
            ticks -= step;
            if self.remaining == 0 {
                emit((self.sum / f64::from(self.input_hz)) as f32);
                self.sum = 0.0;
                self.remaining = self.input_hz;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_sample_rate_is_a_safe_noop() {
        for (in_hz, out_hz) in [(0, 16_000), (48_000, 0), (0, 0)] {
            let mut conv = Converter::new(in_hz, out_hz);
            let mut emitted = Vec::new();
            conv.push(0.5, |s| emitted.push(s));
            assert!(emitted.is_empty());
        }
    }
}
