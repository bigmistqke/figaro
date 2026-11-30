//! Tone shaping after the tuner: a high-shelf "smooth" EQ and a small
//! Freeverb-style reverb. The reference's reverb exposes exactly Freeverb's
//! parameters (room size, damping, width, mix), so this is the same family.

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

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    store: f32,
}

impl Comb {
    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.pos];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.pos] = x + self.store * feedback;
        self.pos = (self.pos + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    pos: usize,
}

impl Allpass {
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.pos];
        let out = b - x;
        self.buf[self.pos] = x + b * 0.5;
        self.pos = (self.pos + 1) % self.buf.len();
        out
    }
}

/// Mono-in Freeverb (Jezar's tunings), mono out.
pub struct Reverb {
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        let k = sample_rate / 44_100.0;
        let len = |n: usize| ((n as f32 * k) as usize).max(1);
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617]
                .iter()
                .map(|&n| Comb { buf: vec![0.0; len(n)], pos: 0, store: 0.0 })
                .collect(),
            allpasses: [556, 441, 341, 225]
                .iter()
                .map(|&n| Allpass { buf: vec![0.0; len(n)], pos: 0 })
                .collect(),
        }
    }

    pub fn reset(&mut self) {
        for c in &mut self.combs {
            c.buf.fill(0.0);
            c.store = 0.0;
        }
        for a in &mut self.allpasses {
            a.buf.fill(0.0);
        }
    }

    /// Returns the wet signal only. `room` and `damp` are 0..=1.
    #[inline]
    pub fn process(&mut self, x: f32, room: f32, damp: f32) -> f32 {
        let feedback = room * 0.28 + 0.7;
        let damp = damp * 0.4;
        let input = x * 0.015;
        let mut out = 0.0;
        for c in &mut self.combs {
            out += c.process(input, feedback, damp);
        }
        for a in &mut self.allpasses {
            out = a.process(out);
        }
        out * 3.0
    }
}
