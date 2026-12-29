//! Entrer dans une archive comme dans un dossier : WinRAR la déplie dans les données d'Ariane,
//! et l'interface la montre à sa vraie place. On y lit et on en copie ; rien n'y est modifié.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::entree::extension;
use crate::ops::Stamp;
use crate::{fil, win};

const ORIGIN: &str = "origine.json";
const KEPT: Duration = Duration::from_secs(24 * 3600);

/// Écrit à côté de ce qui a été déplié.
#[derive(Serialize, Deserialize)]
struct Origin {
    archive: PathBuf,
    stamp: Stamp,
}

fn root() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("ariane-archives-{}", std::process::id()));
    }
    fil::data_dir().join("archives")
}

/// Un `.jar`, un `.apk` ou un `.iso` se lance ou se monte : on n'y entre pas.
pub fn opens(path: &Path) -> bool {
    let ext = extension(&path.to_string_lossy()).to_ascii_lowercase();
    matches!(ext.as_str(), "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" | "bz2" | "cab")
        && win::winrar().is_some()
}

/// Ce chemin est-il dans une archive ouverte ?
pub fn inside(path: &Path) -> bool {
    path.starts_with(root())
}

/// Où cette archive est dépliée. Une archive modifiée depuis a une autre place.
pub fn place(archive: &Path) -> std::io::Result<PathBuf> {
    let meta = archive.metadata()?;
    let key = format!("{}|{}|{:?}", archive.display(), meta.len(), meta.modified()?);
    let name = archive.file_name().unwrap_or_default();
    Ok(root().join(&blake3::hash(key.as_bytes()).to_hex()[..16]).join(name))
}

/// À appeler avant de donner son nom définitif à ce qui vient d'être déplié dans `content`.
pub(crate) fn sign(archive: &Path, content: &Path) -> std::io::Result<()> {
    let origin = Origin { archive: archive.into(), stamp: Stamp::of(content) };
    std::fs::write(content.with_file_name(ORIGIN), serde_json::to_vec(&origin)?)
}

/// Repousse le nettoyage d'une archive rouverte.
pub(crate) fn touch(place: &Path) {
    let sheet = std::fs::File::options().write(true).open(place.with_file_name(ORIGIN));
    let _ = sheet.and_then(|sheet| sheet.set_modified(std::time::SystemTime::now()));
}

fn origin(folder: &Path) -> Option<Origin> {
    serde_json::from_slice(&std::fs::read(folder.join(ORIGIN)).ok()?).ok()
}

/// L'archive dont `path` est la racine dépliée.
pub fn archive(path: &Path) -> Option<PathBuf> {
    let folder = path.parent().filter(|folder| folder.parent() == Some(&root()))?;
    Some(origin(folder)?.archive)
}

/// Dossier du dessus ; en haut d'une archive, celui où elle est rangée.
pub fn above(path: &Path) -> Option<PathBuf> {
    match archive(path) {
        Some(archive) => archive.parent().map(Path::to_path_buf),
        None => path.parent().map(Path::to_path_buf),
    }
}

/// Ce chemin puis tout ce qu'il y a au-dessus, à travers les archives.
pub fn steps(path: &Path) -> impl Iterator<Item = PathBuf> {
    std::iter::successors(Some(path.to_path_buf()), |path| above(path))
}

/// Efface ce qui a été déplié il y a plus d'un jour. Un fichier modifié depuis est gardé :
/// c'est peut-être la seule copie d'un travail.
pub fn clean() {
    for folder in std::fs::read_dir(root()).into_iter().flatten().flatten().map(|folder| folder.path()) {
        let dated = folder.join(ORIGIN).metadata().or_else(|_| folder.metadata()).and_then(|meta| meta.modified());
        if !dated.is_ok_and(|date| date.elapsed().is_ok_and(|age| age > KEPT)) {
            continue;
        }
        let untouched = origin(&folder).is_none_or(|origin| {
            Stamp::of(&folder.join(origin.archive.file_name().unwrap_or_default())) == origin.stamp
        });
        if untouched {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cleaning_keeps_recent_and_changed_archives() {
        let open = |id: &str, old: bool| {
            let content = root().join(id).join("a.zip");
            fs::create_dir_all(&content).unwrap();
            fs::write(content.join("a.txt"), "a").unwrap();
            sign(Path::new(r"C:\a.zip"), &content).unwrap();
            if old {
                let sheet = fs::File::options().write(true).open(content.with_file_name(ORIGIN)).unwrap();
                sheet.set_modified(std::time::SystemTime::now() - 2 * KEPT).unwrap();
            }
            content
        };
        let (recent, old, changed) = (open("essai-1", false), open("essai-2", true), open("essai-3", true));
        fs::write(changed.join("a.txt"), "travail").unwrap();
        clean();
        assert!(recent.exists() && !old.parent().unwrap().exists() && changed.exists());
        for kept in [recent, changed] {
            fs::remove_dir_all(kept.parent().unwrap()).unwrap();
        }
    }
}
