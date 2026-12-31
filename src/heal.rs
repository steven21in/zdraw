//! Healing: a hole in a picture filled with a piece from nearby, fitted to the hole's
//! surroundings.
//!
//! The piece is where the edge round the hole looks most like it. Its texture is kept;
//! the difference in colour along the edge is spread smoothly over the inside (each
//! point the average of its neighbours: Laplace's equation).

use crate::doc::Area;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;

fn rgb(p: u32) -> [i32; 3] {
    [(p >> 16 & 0xFF) as i32, (p >> 8 & 0xFF) as i32, (p & 0xFF) as i32]
}

struct Hole<'a> {
    px: &'a [u32],
    w: i32,
    h: i32,
    hole: &'a [bool],
    /// Some points just outside the hole, and some inside.
    ring: Vec<(i32, i32)>,
    inner: Vec<(i32, i32)>,
}

impl Hole<'_> {
    /// The pixel there, if it can be used.
    fn at(&self, x: i32, y: i32) -> Option<u32> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = (y * self.w + x) as usize;
        (!self.hole[i] && self.px[i] >> 24 == 255).then_some(self.px[i])
    }

    /// How badly the piece (dx, dy) away fits.
    fn cost(&self, dx: i32, dy: i32) -> Option<f32> {
        // Brightness inside the piece: something in it that its own edge hasn't would
        // only be another blemish.
        let light = |p: u32| (rgb(p)[0] * 2 + rgb(p)[1] * 5 + rgb(p)[2]) as f32 / 8.0;
        let spread = |n: f32, sum: f32, sq: f32| (sq / n - (sum / n) * (sum / n)).max(0.0);
        let (mut sum, mut sq) = (0.0, 0.0);
        for &(x, y) in &self.inner {
            let v = light(self.at(x + dx, y + dy)?);
            (sum, sq) = (sum + v, sq + v * v);
        }
        let inside = spread(self.inner.len() as f32, sum, sq);
        let (mut off, mut off2, mut n) = ([0f32; 3], 0f32, 0f32);
        (sum, sq) = (0.0, 0.0);
        for &(x, y) in &self.ring {
            let Some(p) = self.at(x, y) else { continue };
            let q = self.at(x + dx, y + dy)?;
            let (a, b, v) = (rgb(p), rgb(q), light(q));
            for i in 0..3 {
                let d = (a[i] - b[i]) as f32;
                off[i] += d;
                off2 += d * d;
            }
            (sum, sq, n) = (sum + v, sq + v * v, n + 1.0);
        }
        if n == 0.0 {
            return None;
        }
        let mean: f32 = off.iter().map(|o| (o / n) * (o / n)).sum();
        let edge = spread(n, sum, sq);
        Some((off2 / n - mean).max(0.0) + 0.15 * mean + 1.5 * (inside - edge).max(0.0))
    }

    /// The best piece's distance.
    fn find(&self, size: f32, across: f32) -> Option<(i32, i32)> {
        let best: Cell<Option<(f32, i32, i32)>> = Cell::new(None);
        let try_ = |dx: i32, dy: i32, more: f32| {
            if let Some(c) = self.cost(dx, dy) {
                let c = c * more + more;
                if best.get().is_none_or(|b| c < b.0) {
                    best.set(Some((c, dx, dy)));
                }
            }
        };
        let (mut d, end) = (size * 1.15, (3.6 * size).max(1.6 * across));
        while d <= end {
            for k in 0..32 {
                let a = k as f32 * core::f32::consts::PI / 16.0;
                // (Of two that fit alike, the nearer.)
                try_(libm::roundf(d * libm::cosf(a)) as i32, libm::roundf(d * libm::sinf(a)) as i32, 1.0 + 0.1 * d / end);
            }
            d *= 1.3;
        }
        let (_, x, y) = best.get()?;
        for dy in -4..=4 {
            for dx in -4..=4 {
                try_(x + dx, y + dy, 1.0);
            }
        }
        best.get().map(|b| (b.1, b.2))
    }
}

/// At most about `most` of `v`, evenly.
fn some(v: Vec<(i32, i32)>, most: usize) -> Vec<(i32, i32)> {
    let step = v.len().div_ceil(most).max(1);
    v.into_iter().step_by(step).collect()
}

/// Fill `hole` (all inside `on`) of a picture `w` wide; `size` is the brush's width.
pub fn heal(px: &mut [u32], w: usize, hole: &[bool], on: Area, size: f32) {
    let h = px.len() / w;
    let whole = Area::new(0, 0, w as i32, h as i32);
    let b = Area::new(on.x0 - 3, on.y0 - 3, on.x1 + 3, on.y1 + 3).and(whole);
    if b.empty() {
        return;
    }
    let is = |x: i32, y: i32| x >= on.x0 && y >= on.y0 && x < on.x1 && y < on.y1 && hole[y as usize * w + x as usize];
    let (mut ring, mut inner) = (Vec::new(), Vec::new());
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            if is(x, y) {
                inner.push((x, y));
            } else if [(1, 0), (-1, 0), (0, 1), (0, -1), (3, 0), (-3, 0), (0, 3), (0, -3), (2, 2), (-2, 2), (2, -2), (-2, -2)].into_iter().any(|(i, j)| is(x + i, y + j)) {
                ring.push((x, y));
            }
        }
    }
    let edge = ring.clone();
    let f = Hole { px, w: w as i32, h: h as i32, hole, ring: some(ring, 500), inner: some(inner, 1200) };
    let from = f.find(size.max(4.0), libm::hypotf((on.x1 - on.x0) as f32, (on.y1 - on.y0) as f32));
    // How far the piece's colours are off along the edge (or, without a piece, the
    // colours themselves).
    let (bw, bh) = ((b.x1 - b.x0) as usize, (b.y1 - b.y0) as usize);
    let place = |x: i32, y: i32| (y - b.y0) as usize * bw + (x - b.x0) as usize;
    let mut off = vec![[0f32; 3]; bw * bh];
    let mut known = vec![false; bw * bh];
    for &(x, y) in &edge {
        let Some(p) = f.at(x, y) else { continue };
        let q = match from {
            Some((dx, dy)) => match f.at(x + dx, y + dy) {
                Some(q) => rgb(q),
                None => continue,
            },
            None => [0; 3],
        };
        let p = rgb(p);
        off[place(x, y)] = core::array::from_fn(|i| (p[i] - q[i]) as f32);
        known[place(x, y)] = true;
    }
    drop_odd(&edge.iter().map(|&(x, y)| place(x, y)).collect::<Vec<_>>(), &off, &mut known);
    if !known.contains(&true) {
        return;
    }
    // (Averaged over a few neighbours: grain at the edge must not run inwards.)
    let mut even = off.clone();
    for &(x, y) in &edge {
        let i = place(x, y);
        if known[i] {
            let (mut s, mut n) = ([0f32; 3], 0f32);
            for yy in (y - 3).max(b.y0)..(y + 4).min(b.y1) {
                for xx in (x - 3).max(b.x0)..(x + 4).min(b.x1) {
                    if known[place(xx, yy)] {
                        (0..3).for_each(|c| s[c] += off[place(xx, yy)][c]);
                        n += 1.0;
                    }
                }
            }
            even[i] = s.map(|v| v / n);
        }
    }
    spread(&mut even, &known, bw, bh);
    let mut new = Vec::new();
    for y in on.y0..on.y1 {
        for x in on.x0..on.x1 {
            if is(x, y) {
                let q = from.map_or([0; 3], |(dx, dy)| {
                    let (i, j) = ((x + dx).clamp(0, w as i32 - 1), (y + dy).clamp(0, h as i32 - 1));
                    rgb(f.px[j as usize * w + i as usize])
                });
                let o = even[place(x, y)];
                let c = |i: usize| (q[i] as f32 + o[i] + 0.5).clamp(0.0, 255.0) as u32;
                new.push((y as usize * w + x as usize, 0xFF00_0000 | c(0) << 16 | c(1) << 8 | c(2)));
            }
        }
    }
    new.into_iter().for_each(|(i, p)| px[i] = p);
}

/// Leave out the few edge points far off from the others: what is to go often runs on
/// past the edge (a wire, a crease), and its colour mustn't be spread over the inside.
fn drop_odd(edge: &[usize], off: &[[f32; 3]], known: &mut [bool]) {
    let on: Vec<usize> = edge.iter().copied().filter(|&i| known[i]).collect();
    if on.len() < 8 {
        return;
    }
    let middle = |mut v: Vec<f32>| {
        v.sort_unstable_by(f32::total_cmp);
        v[v.len() / 2]
    };
    let mid: [f32; 3] = core::array::from_fn(|c| middle(on.iter().map(|&i| off[i][c]).collect()));
    let far = |i: usize| (0..3).map(|c| libm::fabsf(off[i][c] - mid[c])).fold(0.0, f32::max);
    let most = 24.0 + 4.0 * middle(on.iter().map(|&i| far(i)).collect());
    let odd: Vec<usize> = on.iter().copied().filter(|&i| far(i) > most).collect();
    if odd.len() * 4 <= on.len() {
        odd.into_iter().for_each(|i| known[i] = false);
    }
}

/// Fill the unknown points so that each is the average of its neighbours: first at half
/// the size, then evened out here.
fn spread(v: &mut [[f32; 3]], known: &[bool], w: usize, h: usize) {
    if !known.contains(&false) {
        return;
    }
    if w.max(h) <= 2 {
        let n = known.iter().filter(|k| **k).count().max(1) as f32;
        let mut s = [0f32; 3];
        v.iter().zip(known).filter(|k| *k.1).for_each(|(p, _)| (0..3).for_each(|c| s[c] += p[c] / n));
        v.iter_mut().zip(known).filter(|k| !*k.1).for_each(|(p, _)| *p = s);
        return;
    }
    let (sw, sh) = (w.div_ceil(2), h.div_ceil(2));
    let mut small = vec![[0f32; 3]; sw * sh];
    let mut count = vec![0f32; sw * sh];
    for (i, p) in v.iter().enumerate().filter(|(i, _)| known[*i]) {
        let j = i / w / 2 * sw + i % w / 2;
        (0..3).for_each(|c| small[j][c] += p[c]);
        count[j] += 1.0;
    }
    small.iter_mut().zip(&count).filter(|s| *s.1 > 0.0).for_each(|(s, n)| s.iter_mut().for_each(|c| *c /= n));
    let there: Vec<bool> = count.iter().map(|&n| n > 0.0).collect();
    spread(&mut small, &there, sw, sh);
    for i in (0..w * h).filter(|&i| !known[i]) {
        v[i] = small[i / w / 2 * sw + i % w / 2];
    }
    for _ in 0..10 {
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if known[i] {
                    continue;
                }
                let (l, r) = (if x > 0 { i - 1 } else { i }, if x + 1 < w { i + 1 } else { i });
                let (u, d) = (if y > 0 { i - w } else { i }, if y + 1 < h { i + w } else { i });
                for c in 0..3 {
                    v[i][c] = (v[l][c] + v[r][c] + v[u][c] + v[d][c]) / 4.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wire_over_a_changing_sky() {
        let (w, h) = (600, 400);
        let sky = |x: usize, y: usize| {
            let v = 100 + (x * 60 / w + y * 90 / h) as u32;
            0xFF00_0000 | v << 16 | (v / 2) << 8 | 200
        };
        let mut px: Vec<u32> = (0..w * h).map(|i| sky(i % w, i / w)).collect();
        let wire = |x: usize| 150 + x / 10;
        for x in 0..w {
            (0..4).for_each(|i| px[(wire(x) + i) * w + x] = 0xFF10_1010);
        }
        let mut hole = vec![false; w * h];
        for x in 100..500 {
            for y in wire(x) - 8..wire(x) + 12 {
                hole[y * w + x] = true;
            }
        }
        heal(&mut px, w, &hole, Area::new(100, 150, 500, 212), 20.0);
        for x in 112..488 {
            for y in wire(x) - 8..wire(x) + 12 {
                let (a, b) = (rgb(px[y * w + x]), rgb(sky(x, y)));
                assert!((0..3).all(|i| (a[i] - b[i]).abs() < 8), "{x} {y}: {a:?} for {b:?}");
            }
        }
    }

    #[test]
    fn nothing_near_to_take() {
        // The hole is nearly the whole picture: its edge's colour fills it.
        let (w, h) = (60, 40);
        let mut px = vec![0xFF60_7080u32; w * h];
        let mut hole = vec![false; w * h];
        for y in 2..38 {
            for x in 2..58 {
                (hole[y * w + x], px[y * w + x]) = (true, 0xFF00_0000);
            }
        }
        heal(&mut px, w, &hole, Area::new(2, 2, 58, 38), 30.0);
        assert!(px.iter().all(|&p| p == 0xFF60_7080));
        // And a hole that is all there is stays as it is.
        let mut px = vec![0xFF60_7080u32; 100];
        heal(&mut px, 10, &[true; 100], Area::new(0, 0, 10, 10), 30.0);
        assert!(px.iter().all(|&p| p == 0xFF60_7080));
    }
}
