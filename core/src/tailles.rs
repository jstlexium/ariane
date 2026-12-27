//! Tailles de dossiers et carte de l'espace disque.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use rayon::prelude::*;

use crate::entree::{Kind, extension};
use crate::{Stop, win};

/// Plus gros fichiers retenus par [`survey`].
const BIGGEST: usize = 100;

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    /// Place prise sur le disque.
    pub size: u64,
    pub files: u64,
    /// Dossiers contenus, jusqu'au fond.
    pub folders: u64,
    /// Extension du plus gros fichier trouvé dedans, en minuscules : la couleur d'un dossier sans détail.
    pub main: String,
    /// Date la plus récente trouvée dedans.
    pub newest: Option<SystemTime>,
    /// Nombre d'éléments, pour un regroupement de petits éléments.
    pub gathered: usize,
    /// Vide au-delà de la profondeur demandée ; triés du plus gros au plus petit.
    pub children: Vec<Node>,
}

impl Node {
    /// Regroupement de petits éléments : `path` est leur dossier.
    pub fn crumbs(&self) -> bool {
        self.gathered > 0
    }

    pub fn find(&self, path: &Path) -> Option<&Node> {
        if self.path == path {
            return Some(self);
        }
        self.children.iter().find(|child| !child.crumbs() && path.starts_with(&child.path))?.find(path)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// En minuscules, vide pour les fichiers sans extension.
    pub ext: String,
    pub kind: Kind,
    pub size: u64,
    pub files: u64,
}

/// Tout ce que la vue Espace montre d'un dossier.
#[derive(Clone, Debug)]
pub struct Survey {
    pub root: Node,
    /// Du plus gros au plus petit.
    pub types: Vec<Type>,
    pub biggest: Vec<Node>,
}

impl Survey {
    /// Retire un élément parti du disque, et sa taille de tous ses parents. Faux s'il n'y était pas.
    /// Les types d'un dossier dont le détail n'a pas été gardé restent comptés jusqu'à la prochaine mesure.
    pub fn forget(&mut self, path: &Path) -> bool {
        let Some(gone) = take(&mut self.root, path) else { return false };
        let mut left = vec![&gone];
        while let Some(node) = left.pop() {
            left.extend(&node.children);
            let ext = extension(&node.name).to_ascii_lowercase();
            if node.kind != Kind::Folder
                && !node.crumbs()
                && let Some(one) = self.types.iter_mut().find(|one| one.ext == ext)
            {
                (one.size, one.files) = (one.size.saturating_sub(node.size), one.files.saturating_sub(1));
            }
        }
        self.types.retain(|one| one.files > 0);
        self.types.sort_by_key(|one| Reverse(one.size));
        self.biggest.retain(|file| !file.path.starts_with(path));
        true
    }
}

fn take(node: &mut Node, path: &Path) -> Option<Node> {
    // Les miettes portent le chemin de leur dossier : seul un vrai élément correspond.
    let at = node.children.iter().position(|child| !child.crumbs() && path.starts_with(&child.path))?;
    let gone =
        if node.children[at].path == path { node.children.remove(at) } else { take(&mut node.children[at], path)? };
    (node.size, node.files) = (node.size.saturating_sub(gone.size), node.files.saturating_sub(gone.files));
    node.folders = node.folders.saturating_sub(gone.folders + u64::from(gone.kind == Kind::Folder));
    node.children.sort_by_key(|child| Reverse(child.size));
    Some(gone)
}

/// Totaux partagés par les fils pendant le parcours.
#[derive(Default)]
struct Tally {
    types: Mutex<HashMap<String, (u64, u64)>>,
    biggest: Mutex<BinaryHeap<Reverse<(u64, PathBuf)>>>,
    /// Plus petite taille encore retenue : évite de prendre le verrou pour rien.
    floor: AtomicU64,
}

impl Tally {
    fn add(&self, files: &[Node]) {
        let mut types: HashMap<String, (u64, u64)> = HashMap::new();
        for file in files {
            let sum = types.entry(extension(&file.name).to_ascii_lowercase()).or_default();
            *sum = (sum.0 + file.size, sum.1 + 1);
            if file.size > self.floor.load(Ordering::Relaxed) {
                let mut biggest = self.biggest.lock().unwrap();
                biggest.push(Reverse((file.size, file.path.clone())));
                if biggest.len() > BIGGEST {
                    biggest.pop();
                    self.floor.store(biggest.peek().map_or(0, |least| least.0.0), Ordering::Relaxed);
                }
            }
        }
        let mut all = self.types.lock().unwrap();
        for (ext, (size, count)) in types {
            let sum = all.entry(ext).or_default();
            *sum = (sum.0 + size, sum.1 + count);
        }
    }
}

/// Mesure un dossier en gardant le détail sur `depth` niveaux. `None` si arrêté.
/// Les liens et jonctions ne sont pas suivis : pas de boucle, rien n'est compté deux fois.
pub fn scan(path: &Path, depth: usize, stop: &Stop, seen: &AtomicU64) -> Option<Node> {
    walk(path, &|level, _| level < depth, 0, None, stop, seen)
}

/// Mesure un dossier jusqu'au fond, avec ses types de fichiers et ses plus gros fichiers.
pub fn survey(path: &Path, stop: &Stop, seen: &AtomicU64) -> Option<Survey> {
    let tally = Tally::default();
    // Au fond d'un disque entier, un petit dossier ne ferait pas un pixel : son détail est oublié.
    let keep = |level, size| level < 3 || size >= 1 << 20;
    let root = walk(path, &keep, 0, Some(&tally), stop, seen)?;
    let types = tally.types.into_inner().unwrap().into_iter();
    let mut types: Vec<Type> =
        types.map(|(ext, (size, files))| Type { kind: Kind::of_extension(&ext), ext, size, files }).collect();
    types.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.ext.cmp(&b.ext)));
    let biggest = tally.biggest.into_inner().unwrap().into_sorted_vec();
    let biggest = biggest.into_iter().map(|Reverse((size, path))| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Node {
            kind: Kind::of_extension(extension(&name)),
            name,
            path,
            size,
            files: 1,
            folders: 0,
            main: String::new(),
            newest: None,
            gathered: 0,
            children: Vec::new(),
        }
    });
    Some(Survey { root, types, biggest: biggest.collect() })
}

fn walk(
    path: &Path,
    keep: &(dyn Fn(usize, u64) -> bool + Sync),
    level: usize,
    tally: Option<&Tally>,
    stop: &Stop,
    seen: &AtomicU64,
) -> Option<Node> {
    if stop.stopped() {
        return None;
    }
    let mut files = Vec::new();
    let mut folders = Vec::new();
    // Un dossier refusé compte pour zéro, comme dans l'Explorateur.
    let _ = win::list(path, |item| {
        if item.link {
            return;
        }
        let path = path.join(&item.name);
        if item.dir {
            folders.push(path);
        } else {
            let name = item.name.to_string_lossy().into_owned();
            let (kind, newest) = (Kind::of_extension(extension(&name)), Some(item.modified));
            let main = extension(&name).to_ascii_lowercase();
            files.push(Node {
                name,
                path,
                kind,
                size: item.used,
                files: 1,
                folders: 0,
                main,
                newest,
                gathered: 0,
                children: vec![],
            });
        }
    });
    seen.fetch_add(files.len() as u64, Ordering::Relaxed);
    if let Some(tally) = tally {
        tally.add(&files);
    }
    let folders: Option<Vec<Node>> =
        folders.par_iter().map(|folder| walk(folder, keep, level + 1, tally, stop, seen)).collect();
    let mut children = folders?;
    let below = children.iter().map(|folder| folder.folders + 1).sum();
    children.extend(files);
    let (size, count) = children.iter().fold((0, 0), |(size, count), n| (size + n.size, count + n.files));
    let newest = children.iter().filter_map(|n| n.newest).max();
    let main = children.iter().max_by_key(|n| n.size).map(|n| n.main.clone()).unwrap_or_default();
    if keep(level, size) {
        children.sort_unstable_by_key(|node| Reverse(node.size));
        gather(&mut children, path, size);
        children.shrink_to_fit();
    } else {
        children = Vec::new();
    }
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
    Some(Node {
        name,
        path: path.into(),
        kind: Kind::Folder,
        size,
        files: count,
        folders: below,
        main,
        newest,
        gathered: 0,
        children,
    })
}

/// Regroupe les miettes, trop petites pour la carte, en une seule case qui mène à leur dossier.
fn gather(children: &mut Vec<Node>, folder: &Path, size: u64) {
    // La carte a moins de 400 000 points : plus petit, un élément n'en remplirait pas un. Et garder chaque
    // fichier de quelques Ko prendrait des centaines de Mo de mémoire pour un disque entier.
    let least = (size / 400_000).max(16 << 10);
    let first = children.partition_point(|node| node.size > least).max(40);
    if children.len() <= first + 1 {
        return;
    }
    let crumbs = children.split_off(first);
    children.push(Node {
        name: format!("{} petits éléments", crumbs.len()),
        path: folder.into(),
        kind: Kind::Other,
        size: crumbs.iter().map(|n| n.size).sum(),
        files: crumbs.iter().map(|n| n.files).sum(),
        folders: crumbs.iter().map(|n| n.folders + u64::from(n.kind == Kind::Folder)).sum(),
        main: crumbs[0].main.clone(),
        newest: None,
        gathered: crumbs.len(),
        children: Vec::new(),
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Carte « squarified » : des surfaces proportionnelles, les plus carrées possible.
/// `sizes` doit être décroissant. Rend un rectangle par taille, dans le même ordre.
pub fn treemap(sizes: &[u64], area: Rect) -> Vec<Rect> {
    let total: u64 = sizes.iter().sum();
    let mut rects = Vec::with_capacity(sizes.len());
    if total == 0 || area.w <= 0. || area.h <= 0. {
        rects.resize(sizes.len(), Rect { w: 0., h: 0., ..area });
        return rects;
    }
    let scale = f64::from(area.w) * f64::from(area.h) / total as f64;
    let areas: Vec<f64> = sizes.iter().map(|s| *s as f64 * scale).collect();
    let mut free = area;
    let mut start = 0;
    while start < areas.len() {
        let side = f64::from(free.w.min(free.h)).max(f64::MIN_POSITIVE);
        // Pire allongement d'une rangée : on l'agrandit tant qu'elle devient plus carrée.
        let worst = |sum: f64, largest: f64, smallest: f64| {
            let thickness = sum / side;
            let (long, short) = (largest / thickness, smallest / thickness);
            (long / thickness).max(thickness / short.max(f64::MIN_POSITIVE))
        };
        let mut sum = areas[start];
        let mut end = start + 1;
        while end < areas.len() && areas[end] > 0. {
            let grown = sum + areas[end];
            if worst(grown, areas[start], areas[end]) > worst(sum, areas[start], areas[end - 1]) {
                break;
            }
            sum = grown;
            end += 1;
        }
        if areas[start] <= 0. {
            rects.resize(sizes.len(), Rect { w: 0., h: 0., ..free });
            break;
        }
        let thickness = (sum / side) as f32;
        let mut offset = 0.;
        for area in &areas[start..end] {
            let length = (area / sum * side) as f32;
            rects.push(if free.w >= free.h {
                Rect { x: free.x, y: free.y + offset, w: thickness, h: length }
            } else {
                Rect { x: free.x + offset, y: free.y, w: length, h: thickness }
            });
            offset += length;
        }
        if free.w >= free.h {
            free = Rect { x: free.x + thickness, w: (free.w - thickness).max(0.), ..free };
        } else {
            free = Rect { y: free.y + thickness, h: (free.h - thickness).max(0.), ..free };
        }
        start = end;
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_adds_up_and_does_not_follow_junctions() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("a/b");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("x"), [0; 100]).unwrap();
        std::fs::write(dir.path().join("y"), [0; 50]).unwrap();
        // Une jonction vers son parent ferait tourner un parcours naïf sans fin.
        crate::junction(dir.path(), deep.join("boucle")).unwrap();
        let node = scan(dir.path(), 1, &Stop::default(), &AtomicU64::new(0)).unwrap();
        assert_eq!((node.size, node.files), (150, 2));
        assert_eq!(node.children[0].name, "a");
        assert!(node.children[0].children.is_empty());
        let all = survey(dir.path(), &Stop::default(), &AtomicU64::new(0)).unwrap();
        assert_eq!((all.root.size, all.root.children[0].children[0].children[0].name.as_str()), (150, "x"));
        assert_eq!(all.types, [Type { ext: String::new(), kind: Kind::Other, size: 150, files: 2 }]);
        assert_eq!(all.biggest.iter().map(|n| n.size).collect::<Vec<_>>(), [100, 50]);
        assert!(all.root.newest.is_some());
        assert_eq!((all.root.folders, all.root.find(&deep).map(|b| b.folders)), (2, Some(0)));
        let mut all = all;
        assert!(!all.forget(&dir.path().join("absent")));
        assert!(all.forget(&dir.path().join("a")));
        assert_eq!((all.root.size, all.root.files, all.types[0].size, all.biggest.len()), (50, 1, 50, 1));
        assert_eq!(all.root.folders, 0);
        let stop = Stop::default();
        stop.stop();
        assert!(scan(dir.path(), 1, &stop, &AtomicU64::new(0)).is_none());
    }

    #[test]
    fn crumbs_are_gathered_without_losing_a_byte() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("gros.iso"), vec![0; 10_000_000]).unwrap();
        for i in 0..60 {
            std::fs::write(dir.path().join(format!("{i}.txt")), [0; 10]).unwrap();
        }
        let all = survey(dir.path(), &Stop::default(), &AtomicU64::new(0)).unwrap();
        let children = &all.root.children;
        assert_eq!((children.len(), children[40].name.as_str()), (41, "21 petits éléments"));
        assert_eq!(children.iter().map(|n| n.size).sum::<u64>(), 10_000_600);
        assert_eq!((all.root.files, all.types[0].ext.as_str(), all.types[1].files), (61, "iso", 60));
        assert_eq!((all.root.main.as_str(), children[40].main.as_str(), children[40].crumbs()), ("iso", "txt", true));
    }

    #[test]
    fn treemap_fills_the_area_in_proportion() {
        let area = Rect { x: 10., y: 20., w: 600., h: 400. };
        let sizes = [600, 600, 400, 300, 200, 200, 100, 0];
        let rects = treemap(&sizes, area);
        assert_eq!(rects.len(), sizes.len());
        for (size, rect) in sizes.iter().zip(&rects) {
            assert!((rect.w * rect.h - *size as f32 * 100.).abs() < 1., "{size}: {rect:?}");
            assert!(rect.x >= 9.9 && rect.y >= 19.9 && rect.x + rect.w <= 610.1 && rect.y + rect.h <= 420.1);
        }
        assert_eq!(treemap(&[], area), []);
        assert_eq!(treemap(&[0, 0], area).len(), 2);
    }
}
