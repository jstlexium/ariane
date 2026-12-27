//! Le décor de la vue Espace, calculé point par point : ciel, soleil, planètes.
//! Toutes les images sont en bleu, vert, rouge, opacité (non multipliée).

use rayon::prelude::*;

/// La lumière vient du soleil, à gauche et un peu en haut.
const LIGHT: [f32; 3] = [-0.66, -0.3, 0.688];
/// Inclinaison des planètes : cosinus et sinus.
const TILT: (f32, f32) = (0.947, -0.321);
/// Anneau, en rayons de planète, et son écrasement vu de biais.
const RING: (f32, f32) = (1.36, 2.05);
const FLAT: f32 = 0.26;

/// Demi-côté de l'image d'un astre, en rayons : la place de son halo ou de son anneau.
pub const fn reach(ring: bool) -> f32 {
    if ring { 2.15 } else { 1.3 }
}
pub const SUN_REACH: f32 = 2.;

fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    n ^= (z as u32).wrapping_mul(0xC2B2_AE3D);
    n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
    n = (n ^ (n >> 12)).wrapping_mul(0x297A_2D39);
    (n ^ (n >> 15)) as f32 / u32::MAX as f32
}

/// Bruit doux entre 0 et 1.
fn noise([x, y, z]: [f32; 3]) -> f32 {
    let (i, j, k) = (x.floor(), y.floor(), z.floor());
    let ease = |t: f32| t * t * (3. - 2. * t);
    let (u, v, w) = (ease(x - i), ease(y - j), ease(z - k));
    let at = |a, b, c| hash(i as i32 + a, j as i32 + b, k as i32 + c);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let side = |c| mix(mix(at(0, 0, c), at(1, 0, c), u), mix(at(0, 1, c), at(1, 1, c), u), v);
    mix(side(0), side(1), w)
}

/// Plusieurs finesses de bruit superposées, entre 0 et 1.
fn cloud(mut p: [f32; 3], layers: usize) -> f32 {
    let (mut sum, mut weight) = (0., 0.5);
    for _ in 0..layers {
        sum += weight * noise(p);
        weight *= 0.5;
        p = p.map(|c| c * 2.03 + 17.1);
    }
    sum / (1. - weight * 2.)
}

fn step(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

type Color = [f32; 3];

fn color(rgb: u32) -> Color {
    let [_, red, green, blue] = rgb.to_be_bytes();
    [red, green, blue].map(|c| f32::from(c) / 255.)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn paint(width: usize, height: usize, point: impl Fn(usize, usize) -> (Color, f32) + Sync) -> Vec<u8> {
    let mut pixels = vec![0; width * height * 4];
    pixels.par_chunks_mut((width * 4).max(1)).enumerate().for_each(|(y, line)| {
        for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let ([red, green, blue], alpha) = point(x, y);
            pixel.copy_from_slice(&[blue, green, red, alpha].map(|c| (c * 255.) as u8));
        }
    });
    pixels
}

/// Un ciel profond : presque noir, une voie lactée violette et bleue en travers, des étoiles.
pub fn sky(width: usize, height: usize, scale: f32) -> Vec<u8> {
    /// Côté des carreaux qui portent chacun une étoile, ou aucune.
    const TILE: f32 = 26.;
    paint(width, height, |x, y| {
        let (x, y) = (x as f32 / scale, y as f32 / scale);
        let p = [x / 340., y / 340., 0.7];
        let bend = cloud([p[0] * 0.8, p[1] * 0.8, 4.2], 3);
        // La voie lactée monte de gauche à droite, avec des bords irréguliers.
        let away = (y - height as f32 / scale * 0.84 + x * 0.17 + (bend - 0.5) * 420.) / 210.;
        let milk = (-away * away).exp() * (0.35 + 0.9 * cloud([p[0] * 2.4, p[1] * 2.4, 1.3], 5));
        let mut sum = color(0x050716);
        let hue = step(0.35, 0.65, cloud([p[0], p[1], 9.], 3));
        let glow = mix(color(0x3B2A9E), color(0x15589E), hue);
        for (sum, glow) in sum.iter_mut().zip(glow) {
            *sum += glow * milk * 0.42;
        }
        let (i, j) = ((x / TILE).floor(), (y / TILE).floor());
        let dice = |n| hash(i as i32, j as i32, n);
        if dice(1) < 0.42 + milk * 0.5 {
            let (cx, cy) = ((i + 0.15 + 0.7 * dice(2)) * TILE, (j + 0.15 + 0.7 * dice(3)) * TILE);
            // Beaucoup de petites étoiles, très peu de grosses.
            let size = 0.45 + 1.1 * dice(4).powi(9);
            let shine = (0.25 + 0.75 * dice(5)) * (1. - step(size * 0.4, size + 0.6, (x - cx).hypot(y - cy)));
            let tint = mix(color(0xBFD2FF), color(0xFFE3C2), dice(6));
            sum = mix(sum, tint, shine);
        }
        (sum.map(|c| c.min(1.)), 1.)
    })
}

/// Une boule de feu. L'image fait `SUN_REACH` rayons de chaque côté du centre.
pub fn sun(side: usize) -> Vec<u8> {
    let radius = side as f32 / 2. / SUN_REACH;
    paint(side, side, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / radius - SUN_REACH, (y as f32 + 0.5) / radius - SUN_REACH);
        let far = u.hypot(v);
        let rays = 0.8 + 0.4 * noise([u / far * 3., v / far * 3., 2.]);
        let halo = ((SUN_REACH - far) / (SUN_REACH - 1.)).clamp(0., 1.).powi(3) * 0.62 * rays;
        let outside = (mix(color(0xFF7A1E), color(0xFFC25A), halo), halo.min(1.));
        if far >= 1. {
            return outside;
        }
        let z = (1. - far * far).sqrt();
        let grain = cloud([u * 5., v * 5., z * 5.], 4);
        let hot = mix(color(0xFF9A2B), color(0xFFE08A), step(0.05, 0.75, z));
        let surface = mix(hot, color(0xFFF6D8), step(0.45, 0.8, grain) * 0.6);
        let edge = ((1. - far) * radius).clamp(0., 1.);
        (mix(outside.0, surface, edge), outside.1 + (1. - outside.1) * edge)
    })
}

/// Une planète. `bands` : couleurs et parts, de haut en bas ; une seule donne un astre rocheux.
/// La surface de chaque bande est exactement proportionnelle à sa part.
pub fn planet(side: usize, bands: &[(u32, f32)], seed: u32, ring: bool) -> Vec<u8> {
    let reach = reach(ring);
    let radius = side as f32 / 2. / reach;
    let shift = seed as f32 % 997.;
    let bands: Vec<(Color, f32)> = bands.iter().map(|(rgb, share)| (color(*rgb), *share)).collect();
    let largest = bands.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or([0.5; 3], |band| band.0);
    // Beaucoup de petits cratères, quelques grands.
    let craters: Vec<([f32; 3], f32)> = (0..22)
        .map(|n| {
            let dice = |k| hash(seed as i32, n, k) * 2. - 1.;
            let (a, b, c) = (dice(1), dice(2), dice(3));
            let length = (a * a + b * b + c * c).sqrt().max(0.01);
            ([a / length, b / length, c / length], 0.07 + 0.34 * hash(seed as i32, n, 4).powi(4))
        })
        .collect();
    let sun = [LIGHT[0] * TILT.0 + LIGHT[1] * TILT.1, LIGHT[1] * TILT.0 - LIGHT[0] * TILT.1, LIGHT[2]];
    let skin = |x: f32, y: f32, z: f32| {
        if bands.len() == 1 {
            let mut light = 0.62 + 0.62 * cloud([x * 2.2 + shift, y * 2.2, z * 2.2], 5);
            let ragged = (noise([x * 9. + shift, y * 9., z * 9.]) - 0.5) * 0.22;
            for ([a, b, c], size) in &craters {
                let (dx, dy, dz) = (x - a, y - b, z - c);
                let far = (dx * dx + dy * dy + dz * dz).sqrt();
                let away = far / size + ragged;
                if away > 1.4 {
                    continue;
                }
                // Le bord du côté du soleil jette son ombre dans le creux, l'autre la reçoit de face.
                let facing = (dx * sun[0] + dy * sun[1] + dz * sun[2]) / far.max(0.001);
                let wall = step(0.35, 0.85, away) * (1. - step(0.9, 1.05, away));
                let rim = step(0.9, 1.05, away) * (1. - step(1.05, 1.4, away));
                light *= 1. - 0.12 * (1. - step(0.8, 1., away)) - 0.38 * facing * wall + 0.22 * facing * rim;
            }
            return largest.map(|c| (c * light).min(1.));
        }
        // Des courants étirés d'est en ouest, qui font onduler les bords des bandes.
        let wave = cloud([x * 1.7 + shift, y * 5., z * 1.7], 4) - 0.5;
        let at = ((y + 1.) / 2. + wave * 0.075).clamp(0., 1.);
        let mut top = 0.;
        let mut paint = bands[0].0;
        for (color, share) in &bands {
            paint = mix(paint, *color, step(-0.012, 0.012, at - top));
            top += share;
        }
        let streaks = cloud([x * 2.6 + shift, y * 17. + wave * 5., z * 2.6], 4);
        paint.map(|c| (c * (0.62 + 0.72 * streaks)).min(1.))
    };
    paint(side, side, |px, py| {
        let (u, v) = ((px as f32 + 0.5) / radius - reach, (py as f32 + 0.5) / radius - reach);
        let far = u.hypot(v);
        // Repère incliné de la planète.
        let (x, y) = (u * TILT.0 + v * TILT.1, v * TILT.0 - u * TILT.1);
        let mut seen = {
            let lit = 0.5 + 0.5 * (u * LIGHT[0] + v * LIGHT[1]) / far.max(0.01);
            let glow = ((1.3 - far) / 0.3).clamp(0., 1.).powi(3) * 0.5 * lit;
            (mix(largest, [1.; 3], 0.25), glow)
        };
        if far < 1. {
            let z = (1. - far * far).sqrt();
            let facing = (u * LIGHT[0] + v * LIGHT[1] + z * LIGHT[2]).max(0.);
            let light = 0.13 + 1.02 * facing.powf(0.75);
            let air = (1. - z).powi(3) * (0.15 + facing) * 0.75;
            let ground = skin(x, y, z).map(|c| (c * light).min(1.));
            let edge = ((1. - far) * radius).clamp(0., 1.);
            let surface = mix(ground, mix(largest, [1.; 3], 0.5), air.min(1.));
            seen = (mix(seen.0, surface, edge), seen.1 + (1. - seen.1) * edge);
        }
        if ring && (far >= 1. || y > 0.) {
            let away = x.hypot(y / FLAT);
            let soft = 1.5 / radius;
            let inside = step(RING.0 - soft, RING.0 + soft, away) * (1. - step(RING.1 - soft, RING.1 + soft, away));
            // Des sillons, et l'ombre que la planète jette derrière elle.
            let grooves = 0.35 + 0.65 * noise([away * 15., shift, 0.]);
            let depth = y / FLAT * (1. - FLAT * FLAT).sqrt();
            let along = u * LIGHT[0] + v * LIGHT[1] + depth * LIGHT[2];
            let aside = (u * u + v * v + depth * depth - along * along).max(0.).sqrt();
            let shade = if along < 0. { 0.25 + 0.75 * step(0.92, 1.06, aside) } else { 1. };
            let alpha = inside * grooves * 0.85;
            let dust = mix(largest, [1., 0.95, 0.86], 0.62).map(|c| c * shade * (0.75 + 0.25 * grooves));
            let whole = alpha + seen.1 * (1. - alpha);
            seen = (mix(seen.0, dust, if whole > 0. { alpha / whole } else { 0. }), whole);
        }
        seen
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pixels: &[u8], side: usize, x: f32, y: f32) -> [u8; 4] {
        let at = (y * side as f32) as usize * side + (x * side as f32) as usize;
        pixels[at * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn a_planet_shows_its_bands_and_its_night_side() {
        let side = 200;
        let one = planet(side, &[(0xFF0000, 0.5), (0x0000FF, 0.5)], 3, false);
        let (top, bottom) = (at(&one, side, 0.5, 0.3), at(&one, side, 0.5, 0.75));
        assert!(top[2] > 90 && top[0] < top[2] / 2, "{top:?}");
        assert!(bottom[0] > 90 && bottom[2] < bottom[0] / 2, "{bottom:?}");
        assert_eq!((at(&one, side, 0.01, 0.01)[3], at(&one, side, 0.5, 0.5)[3]), (0, 255));
        let rock = planet(side, &[(0x808080, 1.)], 3, false);
        assert!(at(&rock, side, 0.3, 0.42)[1] > 2 * at(&rock, side, 0.82, 0.62)[1]);
        // L'anneau dépasse de chaque côté, pas en haut.
        let ringed = planet(side, &[(0x808080, 1.)], 3, true);
        assert!(at(&ringed, side, 0.13, 0.63)[3] > 60 && at(&ringed, side, 0.5, 0.1)[3] == 0);
    }

    #[test]
    fn the_sky_is_dark_opaque_and_starry() {
        let sky = sky(400, 300, 1.);
        let light = |pixel: &[u8]| pixel[..3].iter().map(|c| u32::from(*c)).sum::<u32>();
        let mean = sky.chunks(4).map(light).sum::<u32>() / 3 / (400 * 300);
        assert!(mean < 40, "{mean}");
        assert!(sky.chunks(4).all(|pixel| pixel[3] == 255));
        assert!(sky.chunks(4).filter(|pixel| light(pixel) > 450).count() > 20);
        assert_eq!(sun(100)[(50 * 100 + 50) * 4 + 3], 255);
    }
}
