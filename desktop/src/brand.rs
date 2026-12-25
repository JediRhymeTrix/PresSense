/// Rasterize the broken radar sweep at native icon resolution.
pub fn render(size: u32, ring: [u8; 3], camera: bool, badge: bool) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let x = (2. * x as f32 + 1.) / size as f32 - 1.;
            let y = (2. * y as f32 + 1.) / size as f32 - 1.;
            let radius = x * x + y * y;
            let cut = x > 0. && (-0.19..=0.31).contains(&y);
            let sweep = (0.28..=0.59).contains(&radius) && !cut;
            let tail = (0.58..=0.94).contains(&x) && (y + 0.2 - 0.32 * (x - 0.58)).abs() < 0.074;
            pixels.extend_from_slice(&if camera && radius < 0.047 {
                [255, 32, 46, 255]
            } else if sweep || tail {
                [ring[0], ring[1], ring[2], 255]
            } else if badge && radius < 0.95 {
                [20, 43, 37, 255]
            } else {
                [0; 4]
            });
        }
    }
    pixels
}
