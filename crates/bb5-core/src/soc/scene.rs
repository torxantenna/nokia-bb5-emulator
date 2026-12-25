//! What the camera sees: a picture given from outside, or a drawn landscape.

/// The view of the whole sensor, with the phone held upright.
pub const WIDTH: usize = 1024;
pub const HEIGHT: usize = 1280;

/// A picture in red, green and blue bytes, with smaller copies of it that each halve the sides.
pub struct Picture {
    sizes: Vec<(usize, usize, Vec<[u8; 3]>)>,
}

impl Picture {
    /// From red, green, blue and a byte without meaning per pixel. None if the size does not fit.
    pub fn new(width: usize, height: usize, rgba: &[u8]) -> Option<Self> {
        if width == 0 || height == 0 || width.checked_mul(height)?.checked_mul(4)? != rgba.len() {
            return None;
        }
        let mut sizes = vec![(width, height, rgba.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>())];
        while let Some((w, h, from)) = sizes.last().filter(|(w, h, _)| *w > 1 && *h > 1) {
            let (half_w, half_h) = (w / 2, h / 2);
            let to = (0..half_w * half_h)
                .map(|i| {
                    let at = i / half_w * 2 * w + i % half_w * 2;
                    std::array::from_fn(|c| {
                        let sum: u32 = [at, at + 1, at + w, at + w + 1].iter().map(|&a| from[a][c] as u32).sum();
                        ((sum + 2) / 4) as u8
                    })
                })
                .collect();
            sizes.push((half_w, half_h, to));
        }
        Some(Picture { sizes })
    }

    /// The colour at a point of the view, which the picture fills, cut at two sides if its shape
    /// differs. `step` is the distance between the points asked for; all in 1/256 of the view's
    /// pixels.
    fn at(&self, x: i64, y: i64, step: i64) -> [u8; 3] {
        let (w, h, _) = self.sizes[0];
        // Pixels of the picture per pixel of the view, in 1/65536.
        let ratio = ((w << 16) / WIDTH).min((h << 16) / HEIGHT) as i64;
        let level = (0..self.sizes.len() - 1).find(|l| step * ratio < 2 << (24 + l)).unwrap_or(self.sizes.len() - 1);
        let (w, h, pixels) = &self.sizes[level];
        let place = |v: i64, view: usize, full: usize, side: usize| {
            let v = ((v - view as i64 * 128) * ratio >> 16) + full as i64 * 128;
            ((v >> level) - 128).clamp(0, side as i64 * 256 - 256)
        };
        let (x, y) = (place(x, WIDTH, self.sizes[0].0, *w), place(y, HEIGHT, self.sizes[0].1, *h));
        let (left, top, fx, fy) = ((x >> 8) as usize, (y >> 8) as usize, x & 255, y & 255);
        let (right, bottom) = ((left + 1).min(w - 1), (top + 1).min(h - 1));
        let get = |x: usize, y: usize| pixels[y * w + x];
        let (a, b, c, d) = (get(left, top), get(right, top), get(left, bottom), get(right, bottom));
        std::array::from_fn(|i| {
            let line = |p: [u8; 3], q: [u8; 3]| p[i] as i64 * (256 - fx) + q[i] as i64 * fx;
            ((line(a, b) * (256 - fy) + line(c, d) * fy) >> 16) as u8
        })
    }
}

#[derive(Default)]
pub struct Scene {
    pub picture: Option<Picture>,
}

impl Scene {
    /// The colour at a point of the view, `time` being in sixteenths of a second.
    pub fn at(&self, x: i64, y: i64, step: i64, time: u64) -> [u8; 3] {
        if let Some(picture) = &self.picture {
            return picture.at(x, y, step);
        }
        // Four points of the drawing, for smooth edges.
        let q = step / 4;
        let points = [(-q, -q), (q, -q), (-q, q), (q, q)].map(|(dx, dy)| drawn((x + dx) >> 8, (y + dy) >> 8, time as i64));
        std::array::from_fn(|c| (points.iter().map(|p| p[c] as u32).sum::<u32>() / 4) as u8)
    }
}

/// A house in the hills, under a passing cloud.
fn drawn(x: i64, y: i64, time: i64) -> [u8; 3] {
    let disc = |cx: i64, cy: i64, r: i64| (x - cx).pow(2) + (y - cy).pow(2) < r * r;
    let within = |l: i64, t: i64, r: i64, b: i64| (l..r).contains(&x) && (t..b).contains(&y);
    // The house.
    if within(560, 780, 610, 960) && y > 760 || within(330, 850, 390, 910) || within(450, 850, 510, 910) {
        return if within(560, 780, 610, 960) { [110, 60, 40] } else { [250, 230, 130] };
    }
    if within(280, 800, 680, 960) {
        return [235, 225, 205];
    }
    if (680..800).contains(&y) && (x - 480).abs() < 90 + (y - 680) * 5 / 4 {
        return [180, 60, 50];
    }
    // A tree.
    if disc(840, 740, 90) || disc(790, 800, 70) || disc(895, 800, 70) {
        return [40, 110, 50];
    }
    if within(825, 840, 855, 980) {
        return [100, 70, 45];
    }
    // The path to the door, then the meadow and the hills behind it.
    let ground = 940 - (x - 480).pow(2) / 9000;
    if y > ground {
        if y > 955 && (x - 585 + (y - 960) / 3).abs() < 25 + (y - 960) / 4 {
            return [205, 185, 145];
        }
        return [90 - ((y - ground) / 12) as u8, 170 - ((y - ground) / 8) as u8, 70];
    }
    if y > 640 + (x - 850).pow(2) / 1500 {
        return [100, 150, 110];
    }
    if y > 600 + (x - 200).pow(2) / 2200 {
        return [120, 160, 150];
    }
    let cloud = (time * 3) % (WIDTH as i64 + 500) - 250;
    if y < 330 && (disc(cloud, 280, 70) || disc(cloud + 80, 250, 90) || disc(cloud + 170, 285, 65) || within(cloud, 270, cloud + 170, 330)) {
        return [250, 250, 252];
    }
    if disc(780, 230, 90) {
        return [255, 225, 90];
    }
    let depth = (y.clamp(0, 800) / 8) as u8;
    [90 + depth, 160 + depth / 2, 235]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fills_the_view() {
        // Twice as wide as high: the middle is seen, left half red, right half blue.
        let rgba: Vec<u8> = (0..200 * 100).flat_map(|i| if i % 200 < 100 { [255, 0, 0, 0] } else { [0, 0, 255, 0] }).collect();
        let scene = Scene { picture: Picture::new(200, 100, &rgba) };
        for (step, y) in [(256, 0), (256, 1279), (256 * 40, 640)] {
            assert_eq!(scene.at(256 * 300, 256 * y, step, 0), [255, 0, 0]);
            assert_eq!(scene.at(256 * 700, 256 * y, step, 0), [0, 0, 255]);
        }
        assert!(Picture::new(200, 100, &rgba[4..]).is_none());
    }

    #[test]
    fn the_drawing_moves() {
        let scene = Scene::default();
        let row = |t| (0..WIDTH as i64).map(|x| scene.at(x * 256, 280 * 256, 256, t)).collect::<Vec<_>>();
        assert_ne!(row(100), row(150));
    }
}
