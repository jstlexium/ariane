//! Ce qui peut partir sans regret. Rien n'est effacé ici : on propose, la corbeille fait le reste.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::{Duration, SystemTime};

use rayon::prelude::*;

use crate::entree::extension;
use crate::{Stop, tailles, win};

const DAY: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub size: u64,
    pub files: u64,
    /// Dernier changement trouvé dedans.
    pub newest: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct Family {
    pub name: &'static str,
    /// Ce que c'est, et ce que l'enlever change.
    pub why: &'static str,
    /// Coché d'avance : sans valeur pour personne, et rien à refaire après.
    pub sure: bool,
    /// Du plus gros au plus petit.
    pub items: Vec<Item>,
}

impl Family {
    pub fn size(&self) -> u64 {
        self.items.iter().map(|item| item.size).sum()
    }
}

/// Dossiers où chercher. Donnés par l'appelant, pour que les essais ne touchent jamais les vrais.
#[derive(Clone, Debug)]
pub struct Places {
    pub temp: PathBuf,
    /// `%LOCALAPPDATA%`
    pub local: PathBuf,
    /// `%USERPROFILE%`
    pub profile: PathBuf,
    pub downloads: PathBuf,
    /// Où chercher les dossiers de compilation et les dossiers vides.
    pub root: PathBuf,
}

impl Places {
    /// `here` : le dossier ouvert. À l'accueil ou à la racine d'un disque, c'est le dossier personnel
    /// qui est fouillé.
    pub fn of_this_pc(here: Option<&Path>) -> Option<Places> {
        let var = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let profile = var("USERPROFILE")?;
        let downloads = win::known_folders().into_iter().find(|(name, _)| *name == "Téléchargements");
        Some(Places {
            temp: var("TEMP")?,
            local: var("LOCALAPPDATA")?,
            downloads: downloads.map_or_else(|| profile.join("Downloads"), |(_, path)| path),
            root: here.filter(|here| here.parent().is_some()).unwrap_or(&profile).into(),
            profile,
        })
    }
}

/// Cherche ce qui peut partir. `None` si arrêté. Les familles vides sont omises.
pub fn look(places: &Places, now: SystemTime, stop: &Stop, seen: &AtomicU64) -> Option<Vec<Family>> {
    let Places { temp, local, profile, downloads, root } = places;
    let older = |days: u32| move |item: &Item| item.newest.is_none_or(|newest| newest + DAY * days < now);
    let measure = |paths: Vec<PathBuf>| -> Vec<Item> {
        let mut items: Vec<Item> = paths.par_iter().filter_map(|path| weigh(path, stop, seen)).collect();
        items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
        items
    };
    let family = |name, why, sure, items| Family { name, why, sure, items };

    let mut stale = measure(inside(temp));
    stale.retain(older(2));

    let reports = ["CrashDumps", r"Microsoft\Windows\WER\ReportArchive", r"Microsoft\Windows\WER\ReportQueue"];
    let reports = measure(reports.iter().flat_map(|sub| inside(&local.join(sub))).collect());

    let shaders = ["D3DSCache", r"NVIDIA\DXCache", r"NVIDIA\GLCache", r"AMD\DxCache", r"AMD\DxcCache"];
    let mut shaders = measure(shaders.iter().flat_map(|sub| inside(&local.join(sub))).collect());
    // Un jeu en cours garde les siens ouverts.
    shaders.retain(older(2));

    let mut browsers = Vec::new();
    for sub in [
        r"Google\Chrome\User Data",
        r"Microsoft\Edge\User Data",
        r"BraveSoftware\Brave-Browser\User Data",
        r"Vivaldi\User Data",
    ] {
        for profile in inside(&local.join(sub)) {
            let index = profile.join(r"Cache\Cache_Data\index");
            // Ouvert, le navigateur tient son cache : le proposer n'apporterait que des erreurs.
            if index.exists() && win::lockers(&index).is_empty() {
                browsers.extend(["Cache", "Code Cache", "GPUCache"].map(|name| profile.join(name)));
            }
        }
    }
    for profile in inside(&local.join(r"Mozilla\Firefox\Profiles")) {
        let cache = profile.join("cache2");
        if win::lockers(&cache.join("index")).is_empty() {
            browsers.push(cache);
        }
    }
    let browsers = measure(browsers);

    let mut stores: Vec<PathBuf> =
        [r".cargo\registry\cache", r".cargo\registry\src", r".gradle\caches", r".nuget\packages", r".m2\repository"]
            .map(|sub| profile.join(sub))
            .into();
    stores.extend(
        [r"npm-cache\_cacache", r"pip\Cache", r"Yarn\Cache", r"pnpm-cache", r"NuGet\v3-cache", r"go-build"]
            .map(|sub| local.join(sub)),
    );
    let stores = measure(stores);

    let (mut builds, mut hollow) = (Vec::new(), Vec::new());
    explore(root, stop, &mut builds, &mut hollow);
    let builds = measure(builds);
    let hollow = measure(hollow);

    let mut setups = measure(
        inside(downloads)
            .into_iter()
            .filter(|path| {
                let ext = extension(&path.to_string_lossy()).to_ascii_lowercase();
                matches!(ext.as_str(), "exe" | "msi" | "msix" | "appx" | "iso")
            })
            .collect(),
    );
    setups.retain(older(30));

    if stop.stopped() {
        return None;
    }
    let mut families = vec![
        family("Fichiers temporaires", "Laissés par des programmes, intouchés depuis au moins 2 jours.", true, stale),
        family("Rapports de plantage", "Ne servent qu’à qui cherche la cause d’un plantage.", true, reports),
        family(
            "Caches de navigateurs",
            "Les pages se rechargent une fois, mots de passe et sessions restent. Un navigateur ouvert n’est pas listé.",
            false,
            browsers,
        ),
        family("Caches graphiques des jeux", "Refaits par les jeux, avec quelques saccades au début.", false, shaders),
        family(
            "Dossiers de compilation",
            "« target » et « node_modules » : refaits par le projet, avec du temps.",
            false,
            builds,
        ),
        family(
            "Réserves des outils de code",
            "Paquets déjà téléchargés : ils le seront à nouveau au besoin.",
            false,
            stores,
        ),
        family(
            "Vieux installateurs",
            "Dans Téléchargements depuis plus de 30 jours. À toi de voir lesquels.",
            false,
            setups,
        ),
        family("Dossiers vides", "Aucun fichier dedans, à aucun niveau.", false, hollow),
    ];
    families.retain(|family| !family.items.is_empty());
    Some(families)
}

/// Contenu direct d'un dossier, liens exclus. Vide si le dossier n'existe pas.
fn inside(dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let _ = win::list(dir, |item| {
        if !item.link {
            paths.push(dir.join(item.name));
        }
    });
    paths
}

fn weigh(path: &Path, stop: &Stop, seen: &AtomicU64) -> Option<Item> {
    let meta = path.symlink_metadata().ok().filter(|meta| !meta.is_symlink())?;
    if meta.is_dir() {
        let node = tailles::scan(path, 0, stop, seen)?;
        // La date du dossier compte aussi : un programme vient peut-être de le créer, encore vide.
        let newest = node.newest.max(meta.modified().ok());
        return Some(Item { path: path.into(), size: node.size, files: node.files, newest });
    }
    seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Some(Item { path: path.into(), size: meta.len(), files: 1, newest: meta.modified().ok() })
}

/// Trouve les dossiers de compilation et les dossiers vides, sans entrer dans ce qui est caché.
/// Rend vrai si `dir` ne contient aucun fichier.
fn explore(dir: &Path, stop: &Stop, builds: &mut Vec<PathBuf>, hollow: &mut Vec<PathBuf>) -> bool {
    let (mut folders, mut files, mut bare) = (Vec::new(), Vec::new(), true);
    let read = win::list(dir, |item| {
        if item.dir && !item.link && !item.hidden && !item.name.to_string_lossy().starts_with('.') {
            folders.push(item.name);
        } else {
            // Un lien ou un dossier caché n'est pas « rien ».
            bare = false;
            files.push(item.name);
        }
    });
    if read.is_err() || stop.stopped() {
        return false;
    }
    let has = |name: &str| files.iter().any(|file| file.eq_ignore_ascii_case(name));
    let (rust, node) = (has("Cargo.toml"), has("package.json"));
    let mut empty = Vec::new();
    for name in folders {
        let path = dir.join(&name);
        if rust && name == "target" || node && name == "node_modules" {
            builds.push(path);
            bare = false;
        } else if explore(&path, stop, builds, hollow) {
            empty.push(path);
        } else {
            bare = false;
        }
    }
    // Seul le plus haut dossier vide est proposé : le retirer emporte ceux qu'il contient.
    if !bare {
        hollow.append(&mut empty);
    }
    bare
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn proposes_only_what_can_go() {
        let dir = tempfile::tempdir().unwrap();
        let at = |sub: &str| dir.path().join(sub);
        let write = |sub: &str, size: usize| {
            fs::create_dir_all(at(sub).parent().unwrap()).unwrap();
            fs::write(at(sub), vec![0; size]).unwrap();
        };
        write("temp/vieux/a.tmp", 500);
        write("local/CrashDumps/jeu.dmp", 300);
        write("local/Google/Chrome/User Data/Default/Cache/Cache_Data/index", 40);
        write("local/Google/Chrome/User Data/Default/Login Data", 40);
        write("moi/.cargo/registry/cache/x.crate", 70);
        write("moi/.cargo/credentials.toml", 5);
        write("telechargements/setup.exe", 90);
        write("telechargements/photo.jpg", 90);
        write("projets/app/Cargo.toml", 1);
        write("projets/app/target/debug/app.exe", 800);
        // Un « target » sans projet à côté est un dossier comme un autre.
        write("projets/tir/target/cible.png", 60);
        write("projets/site/package.json", 1);
        write("projets/site/node_modules/x/index.js", 200);
        fs::create_dir_all(at("projets/vide/encore/rien")).unwrap();
        fs::create_dir_all(at("projets/.cache/rien")).unwrap();
        crate::junction(at("moi"), at("temp/lien")).unwrap();
        let places = Places {
            temp: at("temp"),
            local: at("local"),
            profile: at("moi"),
            downloads: at("telechargements"),
            root: at("projets"),
        };
        let look = |now| {
            let families = look(&places, now, &Stop::default(), &AtomicU64::new(0)).unwrap();
            let short = |item: &Item| item.path.strip_prefix(dir.path()).unwrap().to_string_lossy().replace('\\', "/");
            families
                .iter()
                .map(|f| (f.name, f.sure, f.items.iter().map(short).collect()))
                .collect::<Vec<(_, _, Vec<_>)>>()
        };
        let builds = ["projets/app/target", "projets/site/node_modules"].map(String::from).to_vec();
        let chrome = "local/Google/Chrome/User Data/Default/Cache".to_string();
        let always = |name| match name {
            "Rapports de plantage" => (name, true, vec!["local/CrashDumps/jeu.dmp".into()]),
            "Caches de navigateurs" => (name, false, vec![chrome.clone()]),
            "Dossiers de compilation" => (name, false, builds.clone()),
            "Réserves des outils de code" => (name, false, vec!["moi/.cargo/registry/cache".into()]),
            _ => ("Dossiers vides", false, vec!["projets/vide".into()]),
        };
        // Tout vient d'être écrit : ni temporaires, ni vieux installateurs.
        let fresh = look(SystemTime::now());
        assert_eq!(
            fresh,
            [
                always("Rapports de plantage"),
                always("Caches de navigateurs"),
                always("Dossiers de compilation"),
                always("Réserves des outils de code"),
                always("Dossiers vides"),
            ]
        );
        let later = look(SystemTime::now() + DAY * 40);
        assert_eq!(later[0], ("Fichiers temporaires", true, vec!["temp/vieux".into()]));
        assert!(later.contains(&("Vieux installateurs", false, vec!["telechargements/setup.exe".into()])));
        let stop = Stop::default();
        stop.stop();
        assert!(super::look(&places, SystemTime::now(), &stop, &AtomicU64::new(0)).is_none());
    }
}
