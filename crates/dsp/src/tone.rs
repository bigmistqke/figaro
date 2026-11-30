//! Tone shaping after the tuner: the high-shelf "smooth" EQ.

/// RBJ-cookbook biquad high shelf.
pub struct HighShelf {
    sample_rate: f32,
    freq: f32,
    gain_db: f32,
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl HighShelf {
    pub fn new(sample_rate: f32, freq: f32) -> Self {
        let mut s = Self { sample_rate, freq, gain_db: f32::NAN, b: [1.0, 0.0, 0.0], a: [0.0; 2], z: [0.0; 2] };
        s.set_gain(0.0);
        s
    }

    pub fn reset(&mut self) {
        self.z = [0.0; 2];
    }

    pub fn set_gain(&mut self, gain_db: f32) {
        if gain_db == self.gain_db {
            return;
        }
        self.gain_db = gain_db;
        let a = 10f32.powf(gain_db / 40.0);
        let w = std::f32::consts::TAU * self.freq / self.sample_rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / 2.0 * std::f32::consts::SQRT_2; // shelf slope S = 1
        let sq = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos + sq);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos - sq);
        let a0 = (a + 1.0) - (a - 1.0) * cos + sq;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos);
        let a2 = (a + 1.0) - (a - 1.0) * cos - sq;
        self.b = [b0 / a0, b1 / a0, b2 / a0];
        self.a = [a1 / a0, a2 / a0];
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        // Transposed direct form II.
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}
