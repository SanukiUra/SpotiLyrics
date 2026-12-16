//! Rust port of AppleMusicIosMesh.cs (WXRIW, Apache-2.0). Pack both endpoints into one lattice.
use super::presets::{LANDSCAPE, PORTRAIT};
use serde::Serialize;
#[derive(Serialize)]
pub struct Mesh {
    pub points: Vec<[f32; 6]>,
    pub indices: Vec<u16>,
}
type Point = [f32; 4];
fn grid(n: usize, mut f: impl FnMut(usize, usize, usize) -> f32) -> Vec<Point> {
    (0..n * n)
        .map(|i| std::array::from_fn(|k| f(i / n, i % n, k)))
        .collect()
}
fn subdivide(input: &[Point], n: usize) -> Vec<Point> {
    let faces = grid(n - 1, |y, x, k| {
        let i = y * n + x;
        (input[i][k] + input[i + 1][k] + input[i + n][k] + input[i + n + 1][k]) / 4.
    });
    grid(2 * n - 1, |r, c, k| {
        let (y, x) = (r / 2, c / 2);
        let (i, j) = (y * n + x, y * (n - 1) + x);
        let v = |p: usize| input[p][k];
        let f = |p: usize| faces[p][k];
        let a = v(i);
        let bx = x == 0 || x == n - 1;
        let by = y == 0 || y == n - 1;
        match (r % 2, c % 2) {
            (1, 1) => f(j),
            (1, 0) if bx => (a + v(i + n)) / 2.,
            (1, 0) => (a + v(i + n) + f(j - 1) + f(j)) / 4.,
            (0, 1) if by => (a + v(i + 1)) / 2.,
            (0, 1) => (a + v(i + 1) + f(j - (n - 1)) + f(j)) / 4.,
            _ if bx && by => a,
            _ if by => (v(i - 1) + 6. * a + v(i + 1)) / 8.,
            _ if bx => (v(i - n) + 6. * a + v(i + n)) / 8.,
            _ => {
                let face = (f(j - n) + f(j - (n - 1)) + f(j - 1) + f(j)) / 4.;
                let edge = ((a + v(i - n)) / 2.
                    + (a + v(i + n)) / 2.
                    + (a + v(i - 1)) / 2.
                    + (a + v(i + 1)) / 2.)
                    / 4.;
                (face + edge * 2. + a) / 4.
            }
        }
    })
}
pub fn create(portrait: bool, slot: usize, controls: Option<usize>, levels: usize) -> Mesh {
    let (mut input, mut n) = if portrait {
        (PORTRAIT[[0, 1, 2, 2, 3][slot.min(4)]].to_vec(), 6)
    } else {
        (LANDSCAPE[slot.min(4)].to_vec(), 9)
    };
    let count = controls.unwrap_or(n).clamp(2, 16);
    if count != n {
        let pos = |x| (x * (n - 1)) as f32 / (count - 1) as f32;
        let mix = |a: f32, b: f32, p: f32| a * (1. - p) + b * p;
        input = grid(count, |y, x, k| {
            let (y, x) = (pos(y), pos(x));
            let (i, j) = (y as usize, x as usize);
            let sample = |row: usize| {
                mix(
                    input[row * n + j][k],
                    input[row * n + (j + 1).min(n - 1)][k],
                    x.fract(),
                )
            };
            mix(sample(i), sample((i + 1).min(n - 1)), y.fract())
        });
        n = count;
    }
    for _ in 0..levels.min(4) {
        input = subdivide(&input, n);
        n = n * 2 - 1;
    }
    let points = input
        .into_iter()
        .enumerate()
        .map(|(i, [x, y, u, v])| {
            [
                x * 2. - 1.,
                y * 2. - 1.,
                u * 2. - 1.,
                v * 2. - 1.,
                (i % n) as f32 / (n - 1) as f32,
                1. - (1. - (i / n) as f32 / (n - 1) as f32),
            ]
        })
        .collect();
    let mut indices = Vec::with_capacity((n - 1) * (n - 1) * 6);
    for y in 0..n - 1 {
        for x in 0..n - 1 {
            let b = (y * n + x) as u16;
            let t = b + n as u16;
            indices.extend_from_slice(&[b, t, t + 1, t + 1, b + 1, b]);
        }
    }
    Mesh { points, indices }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes() {
        for n in [2, 6, 9, 16] {
            for l in 0..=4 {
                let m = create(false, 1, Some(n), l);
                let side = ((n - 1) << l) + 1;
                assert_eq!(m.points.len(), side * side);
                assert_eq!(m.indices.len(), 6 * (side - 1) * (side - 1));
                assert!(m.indices.iter().all(|&i| usize::from(i) < m.points.len()))
            }
        }
    }
    #[test]
    fn preset_map() {
        assert_eq!(
            create(true, 2, None, 2).points,
            create(true, 3, None, 2).points
        )
    }
}
