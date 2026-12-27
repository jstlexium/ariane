//! État git d'un dossier, avec la commande `git` installée.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Ignored,
    New,
    Modified,
    Conflict,
}

#[derive(Clone, Debug, Default)]
pub struct Repo {
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    /// Chemins en minuscules ; un dossier porte l'état le plus fort de son contenu.
    changes: HashMap<PathBuf, Change>,
}

impl Repo {
    pub fn change(&self, path: &Path) -> Option<Change> {
        self.changes.get(&lower(path)).copied()
    }
    pub fn changed(&self) -> bool {
        self.changes.values().any(|c| *c > Change::Ignored)
    }
}

fn lower(path: &Path) -> PathBuf {
    path.to_string_lossy().replace('/', "\\").to_lowercase().into()
}

/// `None` hors d'un dépôt ou sans git.
pub fn status(dir: &Path) -> Option<Repo> {
    let root = dir.ancestors().find(|a| a.join(".git").exists())?;
    let output = Command::new("git")
        // Un dépôt téléchargé peut désigner un programme à lancer dans core.fsmonitor : on l'ignore.
        .args(["-c", "core.fsmonitor=false", "--no-optional-locks", "-C"])
        .arg(root)
        .args(["status", "--porcelain=v2", "--branch", "--ignored", "-z"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()?;
    output.status.success().then(|| parse(root, &String::from_utf8_lossy(&output.stdout)))
}

fn parse(root: &Path, text: &str) -> Repo {
    let mut repo = Repo::default();
    let mut fields = text.split('\0');
    while let Some(line) = fields.next() {
        let mut mark = |path: &str, change: Change| {
            let path = lower(&root.join(path.trim_end_matches('/')));
            // Un dossier ignoré ne colore pas ses parents.
            let parents = if change == Change::Ignored { 1 } else { usize::MAX };
            for folder in path.ancestors().take(parents).take_while(|p| *p != lower(root)) {
                let state = repo.changes.entry(folder.into()).or_insert(change);
                *state = change.max(*state);
            }
        };
        match line.split_once(' ') {
            Some(("#", header)) => match header.split_once(' ') {
                Some(("branch.head", name)) => repo.branch = name.into(),
                Some(("branch.ab", counts)) => {
                    let mut counts = counts.split(' ').map(|n| n.trim_start_matches(['+', '-']).parse().unwrap_or(0));
                    repo.ahead = counts.next().unwrap_or(0);
                    repo.behind = counts.next().unwrap_or(0);
                }
                _ => {}
            },
            Some(("?", path)) => mark(path, Change::New),
            Some(("!", path)) => mark(path, Change::Ignored),
            Some(("1", rest)) => {
                let change = if rest.starts_with('A') { Change::New } else { Change::Modified };
                rest.splitn(8, ' ').nth(7).into_iter().for_each(|path| mark(path, change));
            }
            Some(("2", rest)) => {
                rest.splitn(9, ' ').nth(8).into_iter().for_each(|path| mark(path, Change::Modified));
                fields.next(); // ancien nom
            }
            Some(("u", rest)) => rest.splitn(10, ' ').nth(9).into_iter().for_each(|path| mark(path, Change::Conflict)),
            _ => {}
        }
    }
    repo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2() {
        let text = "# branch.oid abc\0# branch.head main\0# branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 aaa bbb src/Mon fichier.rs\0\
            2 R. N... 100644 100644 100644 aaa bbb R100 neuf.txt\0vieux.txt\0? notes/\0! target/\0";
        let repo = parse(Path::new("C:\\p"), text);
        assert_eq!((repo.branch.as_str(), repo.ahead, repo.behind), ("main", 2, 1));
        let change = |path: &str| repo.change(Path::new(path));
        assert_eq!(change("C:\\p\\src\\mon FICHIER.rs"), Some(Change::Modified));
        assert_eq!(change("C:\\p\\src"), Some(Change::Modified));
        assert_eq!(change("C:\\p\\neuf.txt"), Some(Change::Modified));
        assert_eq!(change("C:\\p\\vieux.txt"), None);
        assert_eq!(change("C:\\p\\notes"), Some(Change::New));
        assert_eq!(change("C:\\p\\target"), Some(Change::Ignored));
        assert_eq!(change("C:\\p"), None);
    }
}
