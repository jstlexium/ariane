//! Fichiers identiques : même taille, puis même début, puis même contenu entier.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use rayon::prelude::*;

use crate::Stop;

#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub size: u64,
    /// L'original supposé en premier.
    pub files: Vec<Copy>,
}

impl Group {
    pub fn wasted(&self) -> u64 {
        self.size * (self.files.len() as u64 - 1)
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Advance {
    pub seen: u64,
    pub compared: u64,
    pub to_compare: u64,
}

/// `None` si arrêté. Les liens, les fichiers vides et ceux en ligne seulement sont ignorés, ainsi que
/// tout ce qui est caché : deux fichiers identiques dans un `.git` sont tous les deux nécessaires.
pub fn find(root: &Path, stop: &Stop, advance: &Mutex<Advance>) -> Option<Vec<Group>> {
    let files = Mutex::new(Vec::new());
    walk(root, stop, &files, advance);
    let mut same_size: HashMap<u64, Vec<Copy>> = HashMap::new();
    for (size, copy) in files.into_inner().unwrap() {
        same_size.entry(size).or_default().push(copy);
    }
    let mut suspects: Vec<(u64, Copy)> = same_size
        .into_iter()
        .filter(|(_, copies)| copies.len() > 1)
        .flat_map(|(size, copies)| copies.into_iter().map(move |copy| (size, copy)))
        .collect();
    // Deux noms du même fichier (lien physique) ne gaspillent rien.
    let mut ids = std::collections::HashSet::new();
    suspects.retain(|(_, copy)| crate::win::file_id(&copy.path).is_none_or(|id| ids.insert(id)));

    for limit in [Some(16 * 1024), None] {
        {
            let mut advance = advance.lock().unwrap();
            (advance.compared, advance.to_compare) = (0, suspects.len() as u64);
        }
        let hashed: Vec<((u64, blake3::Hash), Copy)> = suspects
            .into_par_iter()
            .filter_map(|(size, copy)| {
                let hash = hash(&copy.path, limit, stop);
                advance.lock().unwrap().compared += 1;
                Some(((size, hash.ok()?), copy))
            })
            .collect();
        if stop.stopped() {
            return None;
        }
        let mut groups: HashMap<(u64, blake3::Hash), Vec<Copy>> = HashMap::new();
        for (key, copy) in hashed {
            groups.entry(key).or_default().push(copy);
        }
        groups.retain(|_, copies| copies.len() > 1);
        if limit.is_none() {
            let mut groups: Vec<Group> = groups
                .into_iter()
                .map(|((size, _), mut files)| {
                    // Copier garde la date de modification : c'est la date de création, puis un nom
                    // sans « - copie », qui désignent l'original.
                    files.sort_by_cached_key(|file| {
                        (file.modified, file.created, file.path.as_os_str().len(), file.path.clone())
                    });
                    Group { size, files }
                })
                .collect();
            groups.sort_by_key(|group| std::cmp::Reverse(group.wasted()));
            return Some(groups);
        }
        suspects =
            groups.into_iter().flat_map(|((size, _), copies)| copies.into_iter().map(move |c| (size, c))).collect();
    }
    unreachable!("la dernière passe rend toujours")
}

fn walk(dir: &Path, stop: &Stop, files: &Mutex<Vec<(u64, Copy)>>, advance: &Mutex<Advance>) {
    if stop.stopped() {
        return;
    }
    let Ok(entries) = crate::entree::read_dir(dir) else { return };
    let (folders, plain): (Vec<_>, Vec<_>) =
        entries.into_iter().filter(|e| !e.link && !e.hidden && !e.name.starts_with('.')).partition(|e| e.is_dir());
    advance.lock().unwrap().seen += plain.len() as u64;
    files.lock().unwrap().extend(
        plain
            .into_iter()
            .filter(|e| e.size > 0 && !e.cloud)
            .map(|e| (e.size, Copy { path: e.path, modified: e.modified, created: e.created })),
    );
    folders.par_iter().for_each(|folder| walk(&folder.path, stop, files, advance));
}

/// Empreinte BLAKE3, du début seulement si `limit` est donné.
pub fn hash(path: &Path, limit: Option<u64>, stop: &Stop) -> std::io::Result<blake3::Hash> {
    let mut file = File::open(path)?.take(limit.unwrap_or(u64::MAX));
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        if stop.stopped() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        match file.read(&mut buffer)? {
            0 => return Ok(hasher.finalize()),
            n => hasher.update(&buffer[..n]),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_true_copies_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        std::fs::create_dir(path("sous")).unwrap();
        let big = vec![7u8; 40_000];
        let mut other_end = big.clone();
        *other_end.last_mut().unwrap() = 8;
        std::fs::write(path("a"), &big).unwrap();
        std::fs::write(path("sous/b"), &big).unwrap();
        std::fs::write(path("presque"), &other_end).unwrap();
        std::fs::write(path("vide1"), "").unwrap();
        std::fs::write(path("vide2"), "").unwrap();
        std::fs::hard_link(path("a"), path("lien")).unwrap();
        let groups = find(dir.path(), &Stop::default(), &Mutex::default()).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].files.len(), groups[0].wasted()), (2, 40_000));
        assert!(groups[0].files.iter().any(|f| f.path == path("sous/b")));
    }
}
