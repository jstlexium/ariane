//! Renommer en lot : on édite des noms, on obtient un plan sûr ou la liste des problèmes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::entree::extension;

/// Raison pour laquelle Windows refuserait ce nom.
pub fn check_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("Nom vide");
    }
    if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || name.chars().any(|c| c < ' ') {
        return Err("Caractère interdit : < > : \" / \\ | ? *");
    }
    if name.ends_with(['.', ' ']) {
        return Err("Un nom ne peut pas finir par un point ou une espace");
    }
    if name.encode_utf16().count() > 255 {
        return Err("Nom trop long (255 caractères au plus)");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
    let numbered =
        |prefix| stem.strip_prefix(prefix).is_some_and(|n: &str| n.chars().count() == 1 && "123456789¹²³".contains(n));
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        return Err("Nom réservé par Windows");
    }
    Ok(())
}

/// Déplacements à faire dans l'ordre, cycles compris (`a→b, b→a` passe par un nom provisoire).
/// En cas de refus : (ligne, raison) pour chaque nom fautif, et rien n'est touché.
pub fn plan(paths: &[PathBuf], names: &[String]) -> Result<Vec<(PathBuf, PathBuf)>, Vec<(usize, String)>> {
    if paths.len() != names.len() {
        return Err(vec![(
            names.len().min(paths.len()),
            format!("{} noms pour {} éléments : garde une ligne par élément", names.len(), paths.len()),
        )]);
    }
    let key = |path: &Path| path.to_string_lossy().to_lowercase();
    let sources: HashSet<String> = paths.iter().map(|p| key(p)).collect();
    let mut problems = Vec::new();
    let mut targets: HashMap<String, usize> = HashMap::new();
    let mut moves = Vec::new();
    for (i, (from, name)) in paths.iter().zip(names).enumerate() {
        let to = from.with_file_name(name);
        let changed = from.file_name().is_some_and(|old| old.to_string_lossy() != name.as_str());
        if let Some(first) = targets.insert(key(&to), i) {
            problems.push((i, format!("Même nom que la ligne {}", first + 1)));
        } else if !changed {
            continue;
        } else if let Err(reason) = check_name(name) {
            problems.push((i, reason.to_string()));
        } else if !sources.contains(&key(&to)) && to.symlink_metadata().is_ok() {
            problems.push((i, "Ce nom existe déjà dans le dossier".to_string()));
        } else {
            moves.push((from.clone(), to));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    // Une cible occupée par un autre élément du lot : on libère d'abord toutes ces places.
    let moving: HashSet<String> = moves.iter().map(|(from, _)| key(from)).collect();
    let (mut first, mut second) = (Vec::new(), Vec::new());
    for (i, (from, to)) in moves.into_iter().enumerate() {
        if key(&from) != key(&to) && moving.contains(&key(&to)) {
            let parked = from.with_file_name(format!(".ariane-{}-{i}", std::process::id()));
            first.push((from, parked.clone()));
            second.push((parked, to));
        } else {
            second.push((from, to));
        }
    }
    // Les noms qui libèrent une place passent avant ceux qui la prennent.
    let waiting: HashSet<String> = first.iter().map(|(from, _)| key(from)).collect();
    second.sort_by_key(|(_, to)| waiting.contains(&key(to)) || moving.contains(&key(to)));
    first.extend(second);
    Ok(first)
}

/// Remplacement appliqué à chaque nom. L'extension n'est touchée que si `extensions` est vrai.
pub fn replace(names: &[String], find: &str, with: &str, regex: bool, extensions: bool) -> Result<Vec<String>, String> {
    if find.is_empty() {
        return Ok(names.to_vec());
    }
    let source = if regex { find.to_string() } else { regex::escape(find) };
    let pattern = regex::RegexBuilder::new(&source)
        .case_insensitive(true)
        .build()
        .map_err(|_| "Expression régulière invalide".to_string())?;
    // Hors mode regex, `$1` est un texte comme un autre.
    let with = if regex { with.to_string() } else { with.replace('$', "$$") };
    Ok(names
        .iter()
        .map(|name| {
            let ext = extension(name);
            if extensions || ext.is_empty() {
                return pattern.replace_all(name, with.as_str()).into_owned();
            }
            let stem = &name[..name.len() - ext.len() - 1];
            format!("{}.{ext}", pattern.replace_all(stem, with.as_str()))
        })
        .collect())
}

/// Modèle : `{nom}` garde le nom, `{n}` numérote, `{n:3}` sur trois chiffres, `{ext}` l'extension,
/// `{date}` le jour de modification. Sans `{ext}`, l'extension d'origine est conservée.
pub fn template(paths: &[PathBuf], pattern: &str) -> Vec<String> {
    let number = regex::Regex::new(r"\{n(?::(\d))?\}").unwrap();
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let ext = if path.is_dir() { "" } else { extension(&name) };
            let stem = if ext.is_empty() { &*name } else { &name[..name.len() - ext.len() - 1] };
            let date = path
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| jiff::Timestamp::try_from(t).ok())
                .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).date().to_string())
                .unwrap_or_default();
            let numbered = number.replace_all(pattern, |found: &regex::Captures| {
                let width = found.get(1).map_or(1, |w| w.as_str().parse().unwrap_or(1));
                format!("{:0width$}", i + 1)
            });
            // `{nom}` en dernier : un nom qui contient « {date} » reste tel quel.
            let result = numbered.replace("{date}", &date).replace("{ext}", ext).replace("{nom}", stem);
            if ext.is_empty() || pattern.contains("{ext}") { result } else { format!("{result}.{ext}") }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = names.iter().map(|n| dir.path().join(n)).collect();
        for path in &paths {
            std::fs::write(path, path.file_name().unwrap().to_str().unwrap()).unwrap();
        }
        (dir, paths)
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Joue le plan sans jamais écraser, comme le moteur.
    fn play(moves: &[(PathBuf, PathBuf)]) {
        for (from, to) in moves {
            let same = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
            assert!(same || !to.exists(), "{} écraserait {}", from.display(), to.display());
            std::fs::rename(from, to).unwrap();
        }
    }

    #[test]
    fn swaps_cycles_and_chains_keep_every_file() {
        for (before, after) in [
            (vec!["a", "b"], vec!["b", "a"]),
            (vec!["a", "b", "c"], vec!["b", "c", "a"]),
            (vec!["a", "b", "c"], vec!["b", "c", "d"]),
            (vec!["c", "b", "a"], vec!["d", "c", "b"]),
            (vec!["a", "b"], vec!["A", "b"]),
            (vec!["1.txt", "2.txt"], vec!["2.txt", "3.txt"]),
        ] {
            let (dir, paths) = folder(&before);
            play(&plan(&paths, &names(&after)).unwrap());
            for (old, new) in before.iter().zip(&after) {
                assert_eq!(std::fs::read_to_string(dir.path().join(new)).unwrap(), *old, "{before:?} → {after:?}");
            }
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), before.len());
        }
    }

    #[test]
    fn refuses_what_windows_refuses() {
        let (dir, mut paths) = folder(&["a", "b", "c", "pris"]);
        paths.pop();
        let problems = plan(&paths, &names(&["PRIS", "con.txt", "x?"])).unwrap_err();
        assert_eq!(problems.iter().map(|p| p.0).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(plan(&paths, &names(&["z", "Z", "c"])).unwrap_err()[0].0, 1);
        // `b` garde son nom, `a` ne peut pas le prendre.
        assert!(plan(&paths, &names(&["b", "b", "c"])).is_err());
        assert!(plan(&paths, &names(&["a", "b"])).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 4);
        for bad in ["", "  ", "fin.", "nul", "COM1.log", "LPT¹", "a:b"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        for good in ["console", "COM10", ".gitignore", "été.txt"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn replacement_and_template() {
        let list = names(&["IMG_001.jpg", "IMG_002.JPG"]);
        assert_eq!(replace(&list, "img_", "Nice $1 ", false, false).unwrap(), ["Nice $1 001.jpg", "Nice $1 002.JPG"]);
        assert_eq!(replace(&list, r"IMG_0*(\d+)", "n$1", true, false).unwrap(), ["n1.jpg", "n2.JPG"]);
        assert_eq!(replace(&list, "jpg", "png", false, true).unwrap(), ["IMG_001.png", "IMG_002.png"]);
        assert!(replace(&list, "(", "", true, false).is_err());
        let (_dir, paths) = folder(&["a.txt", "b.tar.gz"]);
        assert_eq!(template(&paths, "{n:3} {nom}"), ["001 a.txt", "002 b.tar.gz"]);
        assert_eq!(template(&paths, "x{n}.{ext}"), ["x1.txt", "x2.gz"]);
    }
}
