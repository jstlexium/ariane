//! La carte : un coussin en relief par fichier, de la couleur de son type, sur toute la surface.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ariane_core::entree::human_size;
use ariane_core::relief::{self, Cushion, Surface};
use ariane_core::tailles::{Node, Rect, Type, treemap};
use gpui_kit::*;
use smallvec::smallvec;

use crate::systeme::{self, System};

const MAX_CELLS: usize = 60_000;
/// Hauteur des coussins du premier niveau, puis ce qu'il en reste à chaque niveau.
const HEIGHT: f32 = 0.3;
const DECAY: f32 = 0.86;

/// Couleurs des types qui prennent le plus de place, du premier au dernier. Les autres sont gris.
const COLORS: [u32; 13] = [
    0x4C8DFF, 0xFF5252, 0x35D07F, 0xFFCB3D, 0x2FD3F0, 0xE45CF2, 0xFF8F3D, 0x8F6BFF, 0xB4E04A, 0xFF7FB0, 0x1FB8A0,
    0xD39A6A, 0x9CC4FF,
];
const REST: u32 = 0x7E8B97;
/// Un type éteint, quand un autre est mis en avant.
const OFF: u32 = 0x2B3252;

pub struct Cell {
    pub path: PathBuf,
    pub name: SharedString,
    pub size: u64,
    pub files: u64,
    pub crumbs: bool,
    /// Type du fichier, ou type principal d'un dossier.
    ext: String,
    /// Dossier dont le contenu est dessiné par-dessus.
    split: bool,
    /// Faux quand le contenu recouvre tout.
    seen: bool,
    rect: Rect,
    surface: Surface,
}

/// Ce qui est sous le pointeur, sur la carte ou parmi les planètes.
pub struct Spot<'a> {
    pub path: &'a Path,
    pub name: SharedString,
    pub size: u64,
    pub files: u64,
    /// Plusieurs petits éléments : `path` est le premier, ou leur dossier.
    pub crumbs: bool,
}

pub struct Chart {
    /// Des planètes, sinon la carte.
    pub planets: bool,
    pub system: System,
    colors: HashMap<String, u32>,
    cells: Vec<Cell>,
    image: Option<Arc<RenderImage>>,
    /// Taille et échelle de ce qui est dessiné. `None` : tout est à refaire.
    drawn: Option<(Size<Pixels>, f32)>,
    area: Bounds<Pixels>,
    pub pointer: Option<Point<Pixels>>,
    /// Type mis en avant, les autres s'éteignent.
    pub ext: Option<String>,
    /// Place utilisée et taille du disque analysé, s'il l'est en entier.
    pub disk: Option<(u64, u64)>,
    /// Dossier agrandi à toute la carte.
    pub zoom: Option<PathBuf>,
}

impl Chart {
    pub fn new(types: &[Type], planets: bool) -> Chart {
        let mut system = System::default();
        system.travel_from(None);
        Chart {
            planets,
            system,
            colors: types.iter().map(|one| one.ext.clone()).zip(COLORS).collect(),
            cells: Vec::new(),
            image: None,
            drawn: None,
            area: Bounds::default(),
            pointer: None,
            ext: None,
            disk: None,
            zoom: None,
        }
    }

    pub fn color(&self, ext: &str) -> u32 {
        self.colors.get(ext).copied().unwrap_or(REST)
    }

    /// La couleur d'un type, éteinte quand un autre est mis en avant.
    fn shade(&self, ext: &str) -> u32 {
        if self.ext.as_ref().is_none_or(|on| on == ext) { self.color(ext) } else { OFF }
    }

    /// Les types d'un élément, du haut en bas de sa planète : le principal au milieu, les autres autour.
    fn bands(&self, node: &Node) -> Vec<(u32, f32)> {
        let mut colors: HashMap<u32, u64> = HashMap::new();
        let mut left = vec![node];
        while let Some(node) = left.pop() {
            left.extend(&node.children);
            if node.children.is_empty() {
                *colors.entry(self.shade(&node.main)).or_default() += node.size;
            }
        }
        let mut colors: Vec<_> = colors.into_iter().collect();
        colors.sort_unstable_by_key(|(color, size)| std::cmp::Reverse((*size, *color)));
        colors.truncate(6);
        let whole: u64 = colors.iter().map(|(_, size)| size).sum();
        let mut bands = std::collections::VecDeque::new();
        for (i, (color, size)) in colors.into_iter().enumerate() {
            let band = (color, size as f32 / whole.max(1) as f32);
            if i % 2 == 0 { bands.push_back(band) } else { bands.push_front(band) }
        }
        // Une seule couleur : en deux bandes, un dossier garde l'air d'une planète de gaz, pas d'un rocher.
        if let (1, false, Some((color, _))) = (bands.len(), node.children.is_empty(), bands.front().copied()) {
            bands = [(color, 0.5), (color, 0.5)].into();
        }
        bands.into()
    }

    /// Les images en service, qu'il faudra rendre à la carte graphique.
    pub fn images(&mut self) -> Vec<Arc<RenderImage>> {
        self.system.images().chain(self.image.take()).collect()
    }

    /// Le contenu, le type choisi ou le zoom a changé.
    pub fn redo(&mut self) {
        self.drawn = None;
    }

    /// Met la vue à cette taille. Rend les images d'avant, à retirer de la carte graphique.
    pub fn prepare(&mut self, root: &Node, area: Bounds<Pixels>, scale: f32) -> Vec<Arc<RenderImage>> {
        self.area = area;
        if self.drawn == Some((area.size, scale)) {
            return Vec::new();
        }
        self.drawn = Some((area.size, scale));
        let old = self.images();
        if self.planets {
            let mut system = std::mem::take(&mut self.system);
            let disk = self.disk.filter(|_| self.zoom.is_none());
            system.arrange(
                self.shown(root),
                disk,
                area.size,
                scale,
                |node| self.bands(node),
                |node| self.shade(&node.main),
            );
            self.system = system;
            return old;
        }
        let mut cells = Vec::new();
        let place = Rect { x: 0., y: 0., w: area.size.width.into(), h: area.size.height.into() };
        layout(self.shown(root), place, Surface::default(), HEIGHT, &mut cells);
        let cushions = cells.iter().filter(|cell| cell.seen).map(|cell| Cushion {
            rect: cell.rect,
            surface: cell.surface,
            color: self.shade(&cell.ext),
        });
        let cushions: Vec<_> = cushions.collect();
        let points = |length: f32| (length * scale).round() as u32;
        let (width, height) = (points(place.w), points(place.h));
        let pixels = relief::draw(&cushions, width as usize, height as usize, scale);
        self.cells = cells;
        let image = image::RgbaImage::from_raw(width, height, pixels).filter(|image| !image.is_empty());
        self.image = image.map(|image| Arc::new(RenderImage::new(smallvec![image::Frame::new(image)])));
        old
    }

    /// Une nouvelle mesure du même dossier : le zoom et le type choisi restent.
    pub fn renew(&mut self, types: &[Type]) {
        let old = std::mem::replace(self, Chart::new(types, self.planets));
        *self = Chart { colors: std::mem::take(&mut self.colors), drawn: None, ..old };
    }

    /// Le dossier qui remplit la carte.
    pub fn shown<'a>(&self, root: &'a Node) -> &'a Node {
        self.zoom.as_ref().and_then(|zoom| root.find(zoom)).unwrap_or(root)
    }

    fn inside(&self, position: Point<Pixels>) -> (f32, f32) {
        (f32::from(position.x - self.area.origin.x), f32::from(position.y - self.area.origin.y))
    }

    /// La case la plus profonde sous ce point.
    fn at(&self, position: Point<Pixels>) -> Option<usize> {
        let (x, y) = self.inside(position);
        let inside = |r: &Rect| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h;
        self.cells.iter().rposition(|cell| inside(&cell.rect))
    }

    pub fn under(&self, position: Point<Pixels>) -> Option<Spot<'_>> {
        if self.planets {
            let (x, y) = self.inside(position);
            return self.system.under(x, y);
        }
        let Cell { path, name, size, files, crumbs, .. } = self.cells.get(self.at(position)?)?;
        Some(Spot { path, name: name.clone(), size: *size, files: *files, crumbs: *crumbs })
    }

    pub fn on_sun(&self, position: Point<Pixels>) -> bool {
        let (x, y) = self.inside(position);
        self.planets && self.system.on_sun(x, y)
    }

    pub fn hovered(&self) -> Option<Spot<'_>> {
        self.under(self.pointer?)
    }

    /// Le pointeur, compté depuis le coin de la carte, et la taille de la carte.
    pub fn pointer_inside(&self) -> Option<(Point<Pixels>, Size<Pixels>)> {
        Some((self.pointer? - self.area.origin, self.area.size))
    }
}

/// Emboîte les cases : un dossier avant ce qu'il contient. Vrai si `area` est entièrement recouverte.
fn layout(node: &Node, area: Rect, surface: Surface, height: f32, cells: &mut Vec<Cell>) -> bool {
    let sizes: Vec<u64> = node.children.iter().map(|child| child.size).collect();
    let mut full = true;
    for (child, rect) in node.children.iter().zip(treemap(&sizes, area)) {
        // Du plus gros au plus petit : après une case invisible, toutes le sont.
        if rect.w * rect.h < 0.4 || cells.len() >= MAX_CELLS {
            return false;
        }
        full &= rect.w >= 1. && rect.h >= 1.;
        let surface = surface.raised(&rect, height);
        let split = !child.children.is_empty() && rect.w > 3. && rect.h > 3.;
        let at = cells.len();
        cells.push(Cell {
            path: child.path.clone(),
            name: child.name.clone().into(),
            size: child.size,
            files: child.files,
            crumbs: child.crumbs(),
            ext: child.main.clone(),
            split,
            seen: true,
            rect,
            surface,
        });
        if split {
            cells[at].seen = !layout(child, rect, surface, height * DECAY, cells);
        }
    }
    full
}

pub fn paint(chart: &Chart, selected: &HashSet<PathBuf>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    if chart.planets {
        let hover = chart.hovered().map(|spot| spot.path);
        return systeme::paint(&chart.system, bounds, hover, selected, window, cx);
    }
    let hover = chart.pointer.and_then(|pointer| chart.at(pointer));
    let radius = px(10.);
    if let Some(image) = &chart.image {
        let _ = window.paint_image(bounds, bounds, Corners::all(radius), image.clone(), 0, false);
    }
    let place = |r: &Rect| Bounds { origin: bounds.origin + point(px(r.x), px(r.y)), size: size(px(r.w), px(r.h)) };
    let font = window.text_style().font();
    for cell in chart.cells.iter().filter(|cell| !cell.split && cell.rect.w > 72. && cell.rect.h > 26.) {
        if chart.ext.as_ref().is_some_and(|ext| *ext != cell.ext) {
            continue;
        }
        let inside = place(&cell.rect);
        let room = ((cell.rect.w - 14.) / 6.6) as usize;
        let mut write = |text: SharedString, top: f32| {
            // Une ombre sous le texte : il se lit sur toutes les couleurs.
            for (shift, color) in [(1., black().opacity(0.6)), (0., white())] {
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(text.clone(), px(12.), &[run], None);
                window.with_content_mask(Some(ContentMask { bounds: inside }), |window| {
                    let at = inside.origin + point(px(7. + shift), px(top + shift));
                    let _ = line.paint(at, px(16.), TextAlign::Left, None, window, cx);
                });
            }
        };
        write(shorten(&cell.name, room), 5.);
        if cell.rect.h > 46. {
            write(human_size(cell.size).into(), 21.);
        }
    }
    for (i, cell) in chart.cells.iter().enumerate() {
        // Comparer les textes : deux longueurs différentes suffisent presque toujours à trancher.
        let chosen = !cell.crumbs && selected.iter().any(|path| path.as_os_str() == cell.path.as_os_str());
        if chosen || hover == Some(i) {
            let around = place(&cell.rect);
            let width = if chosen { 2. } else { 1. };
            window.paint_quad(quad(around, px(3.), transparent_black(), px(width + 1.), black(), BorderStyle::Solid));
            window.paint_quad(quad(around, px(3.), transparent_black(), px(width), white(), BorderStyle::Solid));
        }
    }
}

/// Coupe au milieu : « Program Files » et « Program Files (x86) » ne doivent pas se confondre.
pub fn shorten(name: &SharedString, room: usize) -> SharedString {
    if name.chars().count() <= room {
        return name.clone();
    }
    let (end, start) = (room / 2, room.saturating_sub(room / 2 + 1));
    let chars: Vec<char> = name.chars().collect();
    let part = |part: &[char]| part.iter().collect::<String>();
    format!("{}…{}", part(&chars[..start]).trim_end(), part(&chars[chars.len() - end..]).trim_start()).into()
}

#[cfg(test)]
pub mod tests {
    use std::path::Path;

    use super::*;
    use ariane_core::entree::Kind;
    // `gpui_kit::*` apporte aussi un `test`, qui masquerait celui de Rust.
    use core::prelude::v1::test;

    pub fn node(path: &str, size: u64, children: Vec<Node>) -> Node {
        Node {
            name: path.rsplit('\\').next().unwrap().into(),
            path: Path::new("D:\\").join(path),
            kind: if children.is_empty() { Kind::Other } else { Kind::Folder },
            size,
            files: 1,
            folders: 0,
            main: "bin".into(),
            newest: None,
            gathered: 0,
            children,
        }
    }

    #[test]
    fn shortened_names_stay_distinct() {
        let short = |name: &str| shorten(&name.to_string().into(), 13).to_string();
        assert_eq!(
            (short("Program Files"), short("Program Files (x86)")),
            ("Program Files".into(), "Progra…(x86)".into())
        );
        assert_eq!(shorten(&"🎬🎬🎬🎬🎬".into(), 3).to_string(), "🎬…🎬");
    }

    #[test]
    fn the_deepest_cell_under_the_pointer_wins_and_zoom_fills_the_map() {
        let inside = vec![node("dossier\\a", 60, vec![]), node("dossier\\b", 40, vec![])];
        let root = node("", 200, vec![node("dossier", 100, inside), node("c", 100, vec![])]);
        let mut chart = Chart::new(&[], false);
        let bounds = Bounds { origin: point(px(50.), px(20.)), size: size(px(400.), px(200.)) };
        assert!(chart.prepare(&root, bounds, 1.).is_empty());
        let names: Vec<_> = chart.cells.iter().map(|c| (c.name.to_string(), c.seen)).collect();
        assert_eq!(names, [("dossier", false), ("a", true), ("b", true), ("c", true)].map(|(n, s)| (n.to_string(), s)));
        let name = |chart: &Chart, x: f32, y: f32| chart.under(point(px(x), px(y))).map(|cell| cell.name.to_string());
        assert_eq!(name(&chart, 60., 60.).as_deref(), Some("a"));
        assert_eq!(name(&chart, 440., 60.).as_deref(), Some("c"));
        assert_eq!(name(&chart, 10., 10.), None);
        // Rien n'a changé : rien n'est redessiné.
        assert!(chart.prepare(&root, bounds, 1.).is_empty());
        chart.zoom = Some("D:\\dossier".into());
        chart.redo();
        assert_eq!(chart.prepare(&root, bounds, 1.).len(), 1);
        assert_eq!(name(&chart, 440., 60.).as_deref(), Some("b"));
    }
}
