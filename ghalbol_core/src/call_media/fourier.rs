//! Fourier transform for the two analyses of call sound: `feedback` and `nearness`.

use std::f32::consts::PI;

pub(super) struct Fourier {
    turns: Vec<(f32, f32)>,
}

impl Fourier {
    /// `size` must be a power of two.
    pub(super) fn new(size: usize) -> Self {
        let turn = |i: usize| -2.0 * PI * i as f32 / size as f32;
        Self {
            turns: (0..size / 2).map(|i| turn(i).sin_cos()).collect(),
        }
    }

    /// Transform `re` and `im` in place.
    pub(super) fn run(&self, re: &mut [f32], im: &mut [f32]) {
        let size = 2 * self.turns.len();
        assert!(re.len() == size && im.len() == size);
        let bits = size.trailing_zeros();
        for i in 0..size {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        while half < size {
            for start in (0..size).step_by(2 * half) {
                for k in 0..half {
                    let (sin, cos) = self.turns[k * (size / 2 / half)];
                    let (i, j) = (start + k, start + k + half);
                    let (a, b) = (re[j] * cos - im[j] * sin, re[j] * sin + im[j] * cos);
                    (re[j], im[j]) = (re[i] - a, im[i] - b);
                    re[i] += a;
                    im[i] += b;
                }
            }
            half *= 2;
        }
    }
}
