//! Un dossier vu comme un système solaire : il est le soleil, ce qu'il contient ce sont des planètes à
//! l'échelle, de la plus grosse à la plus petite, et ce qui est trop petit fait une ceinture d'astéroïdes.

use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ariane_core::astres;
use ariane_core::entree::human_size;
use ariane_core::tailles::Node;
use gpui_kit::*;
use smallvec::smallvec;

use crate::browser::folder_name;
use crate::carte::{Spot, shorten};
use crate::theme;

/// Largeur réservée sous chaque planète pour son nom.
const LABEL: f32 = 94.;
/// Plus petite, une planète rejoint la ceinture.
const SMALLEST: f32 = 6.;
/// Au-delà, un dossier porte un anneau : beaucoup de poussière.
pub const DUSTY: u64 = 10_000;
const TRAVEL: Duration = Duration::from_millis(560);

pub struct Planet {
    path: PathBuf,
    name: SharedString,
    size: u64,
    files: u64,
    share: f32,
    x: f32,
    radius: f32,
    /// Place horizontale : la planète, son anneau ou son nom.
    room: f32,
    ring: bool,
    image: Arc<RenderImage>,
}

struct Belt {
    x: f32,
    first: PathBuf,
    label: SharedString,
    size: u64,
    files: u64,
    /// Position, rayon et couleur de chaque rocher.
    rocks: Vec<(f32, f32, f32, u32)>,
}

#[derive(Default)]
pub struct System {
    planets: Vec<Planet>,
    belt: Option<Belt>,
    sun: Option<Arc<RenderImage>>,
    name: SharedString,
    size: u64,
    /// Place utilisée et taille du disque, quand le soleil est un disque entier.
    disk: Option<(u64, u64)>,
    height: f32,
    /// D'où partent les astres quand on entre dans un dossier, et depuis quand.
    travel: Option<(Instant, Option<(f32, f32)>)>,
}

fn picture(side: usize, pixels: Vec<u8>) -> Arc<RenderImage> {
    let buffer = image::RgbaImage::from_raw(side as u32, side as u32, pixels).expect("taille d'image fausse");
    Arc::new(RenderImage::new(smallvec![image::Frame::new(buffer)]))
}

fn seed(path: &Path) -> u32 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(path) as u32
}

impl System {
    fn sun_radius(&self) -> f32 {
        (self.height * 0.6).min(210.)
    }

    /// Centre du soleil : en grande partie hors de la vue.
    fn sun_x(&self) -> f32 {
        -self.sun_radius() * 0.42
    }

    fn middle(&self) -> f32 {
        self.height / 2. - 4.
    }

    /// Range les astres. `bands` donne les couleurs d'un élément, de haut en bas, avec leurs parts.
    pub fn arrange(
        &mut self,
        node: &Node,
        disk: Option<(u64, u64)>,
        area: Size<Pixels>,
        scale: f32,
        bands: impl Fn(&Node) -> Vec<(u32, f32)>,
        color: impl Fn(&Node) -> u32,
    ) {
        (self.name, self.size, self.height) = (folder_name(&node.path).into(), node.size, area.height.into());
        self.disk = disk;
        let points = |radius: f32, reach: f32| ((radius * reach * 2. * scale).round() as usize).max(2);
        let side = points(self.sun_radius(), astres::SUN_REACH);
        self.sun = Some(picture(side, astres::sun(side)));
        let whole = node.size.max(1) as f32;
        let children: Vec<&Node> = node.children.iter().filter(|child| child.size > 0).collect();
        let start = self.sun_x() + self.sun_radius() + if disk.is_some() { 40. } else { 22. };
        let room = (f32::from(area.width) - start - LABEL - 24.).max(LABEL);
        let shown = plan(&children, whole, room, (self.middle() - 44.).max(20.));
        let used: f32 = shown.iter().map(|(_, room)| room).sum();
        // La place qui reste est partagée, sans disperser deux ou trois planètes sur toute la largeur.
        let gap = ((room - used) / (shown.len() + 1) as f32).clamp(0., 60.);
        let mut x = start + gap;
        self.planets.clear();
        for (child, (radius, room)) in children.iter().zip(&shown) {
            let ring = ringed(child);
            let side = points(*radius, astres::reach(ring));
            self.planets.push(Planet {
                path: child.path.clone(),
                name: child.name.clone().into(),
                size: child.size,
                files: child.files,
                share: child.size as f32 / whole,
                x: x + room / 2.,
                radius: *radius,
                room: *room + gap,
                ring,
                image: picture(side, astres::planet(side, &bands(child), seed(&child.path), ring)),
            });
            x += room + gap;
        }
        let rest = &children[shown.len()..];
        self.belt = rest.first().map(|first| {
            let center = (x + LABEL / 2. + 20.).min(f32::from(area.width) - LABEL / 2. - 8.);
            let orbit = center - self.sun_x();
            let rocks = (0..110).map(|i| {
                let dice = |k: u32| (seed(first.path.as_path()) ^ (i * 7919 + k * 104_729)).wrapping_mul(0x9E37_79B1);
                let dice = |k| (dice(k) >> 8) as f32 / (1 << 24) as f32;
                let y = dice(1) * self.height;
                let off = y - self.middle();
                let x = self.sun_x() + (orbit * orbit - off * off).max(0.).sqrt() + (dice(2) + dice(3) - 1.) * 34.;
                (x, y, 0.8 + 2.6 * dice(4).powi(3), color(rest[i as usize % rest.len()]))
            });
            let count: usize = rest.iter().map(|one| one.gathered.max(1)).sum();
            Belt {
                x: center,
                first: first.path.clone(),
                label: crate::views::count(count, "autre", "autres").into(),
                size: rest.iter().map(|one| one.size).sum(),
                files: rest.iter().map(|one| one.files).sum(),
                // Le milieu reste libre pour le texte.
                rocks: rocks.filter(|rock| rock.1 > 46. && (rock.1 - self.middle()).abs() > 26.).collect(),
            }
        });
    }

    pub fn images(&mut self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.sun.take().into_iter().chain(self.planets.drain(..).map(|planet| planet.image))
    }

    /// Les astres partent de cet élément s'il est à l'écran, sinon du soleil.
    pub fn travel_from(&mut self, path: Option<&Path>) {
        let from = path.and_then(|path| self.planets.iter().find(|planet| planet.path == path));
        self.travel = Some((Instant::now(), from.map(|planet| (planet.x, planet.radius))));
    }

    pub fn on_sun(&self, x: f32, y: f32) -> bool {
        (x - self.sun_x()).hypot(y - self.middle()) < self.sun_radius()
    }

    /// La planète, son nom ou la ceinture sous ce point.
    pub fn under(&self, x: f32, y: f32) -> Option<Spot<'_>> {
        let off = y - self.middle();
        let near = |planet: &&Planet| {
            let label = off > 0. && off < planet.radius + 46. && (x - planet.x).abs() < LABEL / 2.;
            label || (x - planet.x).hypot(off) < planet.radius.max(10.)
        };
        if let Some(planet) = self.planets.iter().find(near) {
            let Planet { path, name, size, files, .. } = planet;
            return Some(Spot { path, name: name.clone(), size: *size, files: *files, crumbs: false });
        }
        let belt = self.belt.as_ref().filter(|belt| (x - belt.x).abs() < LABEL / 2.)?;
        Some(Spot { path: &belt.first, name: belt.label.clone(), size: belt.size, files: belt.files, crumbs: true })
    }
}

fn ringed(node: &Node) -> bool {
    node.files >= DUSTY && !node.crumbs()
}

/// Rayon et place des planètes affichées : des disques de surface proportionnelle à la taille,
/// les plus grands possible dans la largeur donnée.
fn plan(children: &[&Node], whole: f32, room: f32, largest: f32) -> Vec<(f32, f32)> {
    let mut most = ((room / LABEL) as usize).max(1);
    loop {
        let placed = fit(&children[..children.len().min(most)], whole, room, largest);
        // Trop petites pour se voir, les dernières prendraient de la place aux autres.
        match placed.last() {
            Some((radius, _)) if *radius < SMALLEST && placed.len() > 1 => most = placed.len() - 1,
            _ => return placed,
        }
    }
}

fn fit(children: &[&Node], whole: f32, room: f32, largest: f32) -> Vec<(f32, f32)> {
    let candidates: Vec<(f32, bool)> = children
        .iter()
        .take_while(|child| !child.crumbs())
        .map(|child| ((child.size as f32 / whole).sqrt(), ringed(child)))
        .collect();
    let Some((first, _)) = candidates.first() else { return Vec::new() };
    let place = |unit: f32| {
        candidates
            .iter()
            .map(|(root, ring)| (unit * root, (unit * root * if *ring { 3.1 } else { 2. } + 16.).max(LABEL)))
            .collect::<Vec<_>>()
    };
    let (mut low, mut high) = (0., largest / first);
    for _ in 0..24 {
        let unit = (low + high) / 2.;
        if place(unit).iter().map(|(_, room)| room).sum::<f32>() > room { high = unit } else { low = unit }
    }
    place(low)
}

/// Le ciel, le même derrière tous les volets de la fenêtre.
#[derive(Default)]
struct Sky(Option<(usize, usize, f32, Arc<RenderImage>)>);
impl Global for Sky {}

pub fn paint_sky(bounds: Bounds<Pixels>, radius: Pixels, window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    // Par paliers : redimensionner la fenêtre ne refait pas le ciel à chaque image.
    let points = |length: Pixels| (f32::from(length) * scale / 256.).ceil().max(1.) as usize * 256;
    let whole = window.viewport_size();
    let (width, height) = (points(whole.width), points(whole.height));
    let known = cx.default_global::<Sky>().0.as_ref();
    if known.is_none_or(|sky| (sky.0, sky.1, sky.2) != (width, height, scale)) {
        let pixels = astres::sky(width, height, scale);
        let Some(buffer) = image::RgbaImage::from_raw(width as u32, height as u32, pixels) else { return };
        let fresh = Arc::new(RenderImage::new(smallvec![image::Frame::new(buffer)]));
        if let Some(old) = cx.global_mut::<Sky>().0.replace((width, height, scale, fresh)) {
            cx.drop_image(old.3, Some(window));
        }
    }
    let Some(image) = cx.global::<Sky>().0.as_ref().map(|sky| sky.3.clone()) else { return };
    let place = Bounds { origin: Point::default(), size: size(px(width as f32 / scale), px(height as f32 / scale)) };
    let _ = window.paint_image(bounds, place, Corners::all(radius), image, 0, false);
}

pub fn paint(
    system: &System,
    bounds: Bounds<Pixels>,
    hover: Option<&Path>,
    selected: &std::collections::HashSet<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let p = theme::space(cx);
    let since = system.travel.map_or(TRAVEL, |(start, _)| start.elapsed());
    let still = since >= TRAVEL || cx.reduce_motion();
    if !still {
        window.request_animation_frame();
    }
    let time = if still { 1. } else { since.as_secs_f32() / TRAVEL.as_secs_f32() };
    let ease = 1. - (1. - time).powi(3);
    let (sun_x, sun_radius, middle) = (system.sun_x(), system.sun_radius(), system.middle());
    let (from_x, from_radius) = system.travel.and_then(|travel| travel.1).unwrap_or((sun_x, sun_radius));
    let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
    let disc = |x: f32, y: f32, radius: f32| Bounds {
        origin: at(x - radius, y - radius),
        size: size(px(radius * 2.), px(radius * 2.)),
    };
    let glide = |to: f32| from_x + (to - from_x) * ease;
    let font = window.text_style().font();
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // Les orbites, centrées sur le soleil.
        let sun_at = glide(sun_x);
        for planet in &system.planets {
            let orbit = glide(planet.x) - sun_at;
            let mut path = PathBuilder::stroke(px(1.));
            for i in 0..=48 {
                let angle = (i as f32 / 24. - 1.) * (system.height * 0.62 / orbit.max(1.)).min(1.4);
                let spot = at(sun_at + orbit * angle.cos(), middle + orbit * angle.sin());
                if i == 0 { path.move_to(spot) } else { path.line_to(spot) }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, p.ink.opacity(0.1 * ease));
            }
        }
        if let Some(belt) = &system.belt {
            for (x, y, radius, color) in &belt.rocks {
                let color: Hsla = rgb(*color).into();
                let rock = fill(disc(glide(*x), *y, *radius), color.blend(p.ink3.opacity(0.35)).opacity(ease));
                window.paint_quad(rock.corner_radii(px(*radius)));
            }
        }
        if let Some(sun) = &system.sun {
            let radius = from_radius + (sun_radius - from_radius) * ease;
            let place = disc(sun_at, middle, radius * astres::SUN_REACH);
            let _ = window.paint_image(place, place, Corners::default(), sun.clone(), 0, false);
        }
        // La jauge du disque, autour du soleil : pleine en bas, vide en haut.
        if let Some((used, total)) = system.disk {
            let radius = sun_radius + 13.;
            let half = ((middle - 48.) / radius).clamp(0.2, 0.95).asin();
            let mut arc = |from: f32, to: f32, color: Hsla| {
                let mut path = PathBuilder::stroke(px(6.));
                for i in 0..=48 {
                    let angle = half - 2. * half * (from + (to - from) * i as f32 / 48.);
                    let spot = at(sun_at + radius * angle.cos(), middle + radius * angle.sin());
                    if i == 0 { path.move_to(spot) } else { path.line_to(spot) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color.opacity(ease));
                }
            };
            let full = (used as f32 / total.max(1) as f32).clamp(0., 1.);
            arc(full, 1., p.chrome.blend(p.ink.opacity(0.28)));
            arc(0., full * ease, if full > 0.9 { p.danger } else { p.ink });
        }
        for planet in &system.planets {
            let (x, radius) = (glide(planet.x), planet.radius * ease);
            let place = disc(x, middle, radius * astres::reach(planet.ring));
            let _ = window.paint_image(place, place, Corners::default(), planet.image.clone(), 0, false);
            let chosen = selected.contains(&planet.path);
            if chosen || hover == Some(planet.path.as_path()) {
                let around = radius + 7.;
                let (width, color) = if chosen { (2.5, p.ink) } else { (1.5, p.ink.opacity(0.6)) };
                let clear = transparent_black();
                let ring = quad(disc(x, middle, around), px(around), clear, px(width), color, BorderStyle::Solid);
                window.paint_quad(ring);
            }
        }
        // Les textes arrivent quand les astres sont presque en place.
        let shown = ((time - 0.55) / 0.45).clamp(0., 1.);
        let mut write = |text: SharedString, room: f32, middle: f32, top: f32, size: f32, bold: bool, color: Hsla| {
            let run = |text: &SharedString| TextRun {
                len: text.len(),
                font: Font { weight: if bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }, ..font.clone() },
                color: color.opacity(shown),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let mut line = window.text_system().shape_line(text.clone(), px(size), &[run(&text)], None);
            let letters = text.chars().count();
            let mut kept = letters.min((letters as f32 * room / f32::from(line.width).max(1.)) as usize + 1);
            while f32::from(line.width) > room && kept > 4 {
                kept -= 1;
                let text = shorten(&text, kept);
                line = window.text_system().shape_line(text.clone(), px(size), &[run(&text)], None);
            }
            let left = (middle - f32::from(line.width) / 2.).max(6.);
            let _ = line.paint(at(left, top), px(size + 4.), TextAlign::Left, None, window, cx);
        };
        for planet in &system.planets {
            let top = middle + planet.radius + 11.;
            let room = planet.room.max(LABEL) - 8.;
            write(planet.name.clone(), room, planet.x, top, 13., true, p.ink);
            let share = crate::espace::percent(planet.share);
            write(
                format!("{}, {share}", human_size(planet.size)).into(),
                room,
                planet.x,
                top + 17.,
                12.,
                false,
                p.ink2,
            );
        }
        if let Some(belt) = &system.belt {
            write(belt.label.clone(), LABEL, belt.x, middle - 18., 13., true, p.ink);
            write(human_size(belt.size).into(), LABEL, belt.x, middle, 12., false, p.ink2);
        }
        let edge = (sun_x + sun_radius) * 0.46;
        let (dark, wide) = (theme::night_sky().on_ink(), 2. * edge - 14.);
        match system.disk {
            Some((used, total)) => {
                write(system.name.clone(), wide, edge, middle - 41., 14., true, dark);
                write(human_size(used).into(), wide, edge, middle - 20., 24., true, dark);
                write("utilisés sur".into(), wide, edge, middle + 12., 12., false, dark);
                write(human_size(total).into(), wide, edge, middle + 28., 17., true, dark);
            }
            None => {
                write(system.name.clone(), wide, edge, middle - 17., 14., true, dark);
                write(human_size(system.size).into(), wide, edge, middle + 2., 12., true, dark);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carte::tests::node;
    use core::prelude::v1::test;

    #[test]
    fn planets_keep_the_scale_and_fit_in_the_width() {
        let nodes: Vec<Node> = [5200, 2900, 840, 630, 170, 120, 30, 1].map(|size| node("x", size, vec![])).into();
        let nodes: Vec<&Node> = nodes.iter().collect();
        let placed = plan(&nodes, 9891., 900., 110.);
        assert!(placed.iter().map(|(_, room)| room).sum::<f32>() <= 900.);
        let ratio = (placed[0].0 / placed[2].0).powi(2);
        assert!((ratio - 5200. / 840.).abs() < 0.01, "{ratio}");
        // Trop petite pour se voir, la dernière va dans la ceinture.
        assert!(placed.len() < 8 && placed.iter().all(|(radius, _)| *radius >= SMALLEST));
        assert!(plan(&[], 1., 900., 110.).is_empty());
        assert_eq!(plan(&nodes[..1], 5200., 900., 110.).len(), 1);
    }

    #[test]
    fn names_belong_to_their_planet_and_the_rest_to_the_belt() {
        let root =
            node("", 1001, vec![node("grand", 700, vec![]), node("petit", 300, vec![]), node("rien", 1, vec![])]);
        let mut system = System::default();
        system.arrange(&root, None, size(px(900.), px(300.)), 1., |_| vec![(0xFF0000, 1.)], |_| 0xFF0000);
        let name = |x: f32, y: f32| system.under(x, y).map(|spot| (spot.name.to_string(), spot.crumbs));
        let (big, belt) = (system.planets[0].x, system.belt.as_ref().unwrap().x);
        assert_eq!(name(big, 130.), Some(("grand".into(), false)));
        assert_eq!(name(big, 130. + system.planets[0].radius + 20.), Some(("grand".into(), false)));
        assert_eq!(name(belt, 130.), Some(("1 autre".into(), true)));
        assert!(system.on_sun(10., 130.) && !system.on_sun(big, 130.));
        assert_eq!(system.images().count(), 3);
    }
}
