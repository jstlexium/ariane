//! Coussins en relief d'une carte d'espace : chaque dossier bombe un peu ce qu'il contient, et la lumière
//! rend l'emboîtement lisible sans cadre ni texte. D'après « Cushion Treemaps », van Wijk et van de Wetering, 1999.

use rayon::prelude::*;

use crate::tailles::Rect;

/// Lignes de pixels confiées à un même fil.
const BAND: usize = 32;
/// Part de lumière reçue même à l'ombre.
const AMBIENT: f32 = 0.34;
/// Direction de la lumière, de longueur 1 : d'en haut à gauche, presque de face.
const LIGHT: [f32; 3] = [-0.1, -0.13, 0.9865];

/// Pente d'une surface en un point : `a * x + b` dans chaque sens.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Surface {
    x: (f32, f32),
    y: (f32, f32),
}

impl Surface {
    /// Ajoute une bosse de cette hauteur, nulle aux bords du rectangle.
    pub fn raised(self, rect: &Rect, height: f32) -> Surface {
        let bump = |(a, b): (f32, f32), from: f32, length: f32| {
            let slope = 4. * height / length.max(1.);
            (a - 2. * slope, b + slope * (2. * from + length))
        };
        Surface { x: bump(self.x, rect.x, rect.w), y: bump(self.y, rect.y, rect.h) }
    }

    fn light(&self, x: f32, y: f32) -> f32 {
        let (dx, dy) = (self.x.0 * x + self.x.1, self.y.0 * y + self.y.1);
        let facing = (LIGHT[2] - dx * LIGHT[0] - dy * LIGHT[1]) / (dx * dx + dy * dy + 1.).sqrt();
        AMBIENT + (1. - AMBIENT) * facing.max(0.)
    }
}

#[derive(Clone, Debug)]
pub struct Cushion {
    pub rect: Rect,
    pub surface: Surface,
    /// 0xRRGGBB
    pub color: u32,
}

/// Dessine les coussins dans l'ordre, en pixels bleu, vert, rouge, opacité. `scale` : pixels par unité.
pub fn draw(cushions: &[Cushion], width: usize, height: usize, scale: f32) -> Vec<u8> {
    let mut pixels = vec![0; width * height * 4];
    let edge = |at: f32, most: usize| ((at * scale).round().max(0.) as usize).min(most);
    pixels.par_chunks_mut((width * 4 * BAND).max(1)).enumerate().for_each(|(band, pixels)| {
        let first = band * BAND;
        let last = first + pixels.len() / (width * 4);
        for Cushion { rect, surface, color } in cushions {
            let (top, bottom) = (edge(rect.y, height).max(first), edge(rect.y + rect.h, height).min(last));
            let (left, right) = (edge(rect.x, width), edge(rect.x + rect.w, width));
            let [_, red, green, blue] = color.to_be_bytes().map(f32::from);
            for y in top..bottom {
                let line = &mut pixels[((y - first) * width + left) * 4..((y - first) * width + right) * 4];
                for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let light = surface.light((left + x) as f32 / scale + 0.5, y as f32 / scale + 0.5);
                    pixel.copy_from_slice(&[(blue * light) as u8, (green * light) as u8, (red * light) as u8, 255]);
                }
            }
        }
    });
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cushions_fill_their_place_and_catch_the_light_from_the_top_left() {
        let rect = Rect { x: 10., y: 0., w: 40., h: 40. };
        let surface = Surface::default().raised(&rect, 0.5);
        let (width, height) = (120, 90);
        let pixels = draw(&[Cushion { rect, surface, color: 0xFF8000 }], width, height, 2.);
        let at = |x: usize, y: usize| &pixels[(y * width + x) * 4..][..4];
        // Rien hors de sa place, tout dedans, à deux pixels par unité.
        assert_eq!((at(19, 5)[3], at(20, 0)[3], at(99, 79)[3], at(100, 5)[3], at(30, 80)[3]), (0, 255, 255, 0, 0));
        let red = |x, y| at(x, y)[2];
        assert!(red(55, 35) > 240, "{}", red(55, 35));
        assert!(red(22, 40) > red(97, 40) && red(60, 2) > red(60, 77));
        assert_eq!((at(55, 35)[0], at(55, 35)[1] / 8), (0, red(55, 35) / 16));
    }
}
