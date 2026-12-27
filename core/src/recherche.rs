//! Recherche dans un dossier et tout ce qu'il contient, en parallèle, résultats au fil de l'eau.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use rayon::prelude::*;

use crate::Stop;
use crate::entree::{Entry, read_dir};
use crate::requete::Query;

/// `found` reçoit chaque lot dès qu'un dossier est lu ; `seen` compte les éléments examinés.
pub fn search(
    root: &Path,
    query: &Query,
    hidden: bool,
    stop: &Stop,
    seen: &AtomicU64,
    found: &(dyn Fn(Vec<Entry>) + Sync),
) {
    walk(root, query, hidden, SystemTime::now(), stop, seen, found);
}

fn walk(
    dir: &Path,
    query: &Query,
    hidden: bool,
    now: SystemTime,
    stop: &Stop,
    seen: &AtomicU64,
    found: &(dyn Fn(Vec<Entry>) + Sync),
) {
    if stop.stopped() {
        return;
    }
    let Ok(mut entries) = read_dir(dir) else { return };
    entries.retain(|e| hidden || !e.hidden);
    seen.fetch_add(entries.len() as u64, Ordering::Relaxed);
    let folders: Vec<_> = entries.iter().filter(|e| e.is_dir() && !e.link).map(|e| e.path.clone()).collect();
    entries.retain(|e| query.matches(e, now));
    if query.content.is_some() {
        entries = entries.into_par_iter().filter(|e| !stop.stopped() && query.matches_content(e)).collect();
    }
    if !entries.is_empty() {
        found(entries);
    }
    folders.par_iter().for_each(|folder| walk(folder, query, hidden, now, stop, seen, found));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn searches_names_and_contents_below() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        std::fs::write(dir.path().join("a/b/Facture mai.txt"), "total 42 euros").unwrap();
        std::fs::write(dir.path().join("a/facture.txt"), "rien").unwrap();
        let run = |text: &str| {
            let names = Mutex::new(Vec::new());
            let keep = |batch: Vec<Entry>| names.lock().unwrap().extend(batch.into_iter().map(|e| e.name));
            search(dir.path(), &Query::parse(text), true, &Stop::default(), &AtomicU64::new(0), &keep);
            let mut names = names.into_inner().unwrap();
            names.sort();
            names
        };
        assert_eq!(run("facture"), ["Facture mai.txt", "facture.txt"]);
        assert_eq!(run("facture contenu:euros"), ["Facture mai.txt"]);
        assert_eq!(run("type:dossier"), ["a", "b"]);
    }
}
