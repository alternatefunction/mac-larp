// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! The two mouse pointers of the screenshot tool: a plus with a ring for areas, and a camera for windows.

/// The pointers: a plus with a ring, and a camera. Their picture, its side and the point that counts.
///
/// The plus is white with a black border, both equally thick and exactly on the pixels.
pub fn crosshair(z: f32) -> (Vec<u8>, u16, u16) {
    const ARM: f32 = 10.0;
    const RING: f32 = 6.0;
    let line = z.round().max(1.0);
    let half = line / 2.0;
    let arm = (ARM * z).round() + half;
    let n = (2.0 * (arm + line)) as u32;
    let mid = n as f32 / 2.0;
    drawn(n, 1.0, |x, y| {
        let (x, y) = ((x - mid).abs(), (y - mid).abs());
        let r = (x * x + y * y).sqrt();
        let shape = |more: f32| {
            let bar = |a: f32, b: f32| a <= half + more && b <= arm + more;
            bar(x, y) || bar(y, x) || (r - RING * z).abs() <= half + more
        };
        match () {
            _ if shape(0.0) => Some(255),
            _ if shape(line) => Some(0),
            _ => None,
        }
    })
}
pub fn camera(z: f32) -> (Vec<u8>, u16, u16) {
    const SIDE: f32 = 23.0;
    pointer(SIDE, z, |x, y| {
        // Its measures are for a side of 31.
        let (x, y) = (x * 31.0 / SIDE, y * 31.0 / SIDE);
        let body = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32, g: f32| {
            let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let (hx, hy) = ((x1 - x0) / 2.0 + g - r, (y1 - y0) / 2.0 + g - r);
            let (dx, dy) = (((x - cx).abs() - hx).max(0.0), ((y - cy).abs() - hy).max(0.0));
            (dx * dx + dy * dy).sqrt() <= r
        };
        let r = ((x - 15.5).powi(2) + (y - 16.5).powi(2)).sqrt();
        let shape = |g: f32| body(4.0, 9.0, 27.0, 24.5, 3.0, g) || body(10.5, 6.0, 20.5, 12.0, 2.0, g);
        if !shape(1.2) {
            None
        } else if !shape(0.0) || (4.2..=5.6).contains(&r) {
            Some(30)
        } else {
            Some(250)
        }
    })
}
/// One that is this large where nothing is enlarged.
fn pointer(side: f32, z: f32, ink: impl Fn(f32, f32) -> Option<u8>) -> (Vec<u8>, u16, u16) {
    // An odd side has a pixel in the middle.
    let n = (side * z).round() as u32 | 1;
    drawn(n, side / n as f32, ink)
}
/// Draws one by looking at 16 points in every pixel. `ink` gives how bright a point is.
fn drawn(n: u32, k: f32, ink: impl Fn(f32, f32) -> Option<u8>) -> (Vec<u8>, u16, u16) {
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (mut sum, mut seen) = (0u32, 0u32);
            for i in 0..16 {
                let (a, b) = ((i % 4) as f32 + 0.5, (i / 4) as f32 + 0.5);
                if let Some(v) = ink((x as f32 + a / 4.0) * k, (y as f32 + b / 4.0) * k) {
                    (sum, seen) = (sum + v as u32, seen + 1);
                }
            }
            let v = sum.checked_div(seen).unwrap_or(0) as u8;
            px.extend([v, v, v, (seen * 255 / 16) as u8]);
        }
    }
    (px, n as u16, (n / 2) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pointers_have_their_point_in_the_middle() {
        for z in [1.0, 1.25, 1.5, 2.0, 3.0] {
            for (px, n, hot) in [crosshair(z), camera(z)] {
                assert_eq!(px.len(), n as usize * n as usize * 4);
                assert_eq!(hot, n / 2);
            }
            let (px, n, hot) = crosshair(z);
            let mid = (hot as usize * n as usize + hot as usize) * 4;
            assert_eq!(px[mid..mid + 4], [255; 4], "{z}");
            // Nothing about the plus is blurred: across the end of an arm there is black, white and black.
            let line = z.round() as usize;
            let row: Vec<_> = px[line * n as usize * 4..][..n as usize * 4]
                .chunks_exact(4)
                .map(|c| (c[0], c[3]))
                .collect();
            let seen: Vec<_> = row.into_iter().filter(|p| p.1 > 0).collect();
            let want = [vec![(0, 255); line], vec![(255, 255); line], vec![(0, 255); line]].concat();
            assert_eq!(seen, want, "{z}");
        }
    }
}
