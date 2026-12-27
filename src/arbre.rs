//! L'arborescence de la vue Espace : des lignes qui se déplient, triées par la colonne choisie.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ariane_core::entree::{Kind, natural};
use ariane_core::tailles::Node;
use gpui_kit::*;

use crate::browser::folder_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Files,
    Folders,
    Modified,
}

#[derive(Clone)]
pub struct Branch {
    pub path: PathBuf,
    pub name: SharedString,
    pub kind: Kind,
    pub size: u64,
    pub files: u64,
    pub folders: u64,
    pub newest: Option<SystemTime>,
    pub depth: usize,
    /// Part du dossier qui le contient.
    pub share: f32,
    /// `None` : rien à déplier.
    pub open: Option<bool>,
    pub crumbs: bool,
}

pub struct Tree {
    pub branches: Vec<Branch>,
    open: HashSet<PathBuf>,
    pub cursor: Option<PathBuf>,
    pub column: Column,
    pub descending: bool,
    pub scroll: UniformListScrollHandle,
}

impl Tree {
    pub fn new(root: &Node) -> Tree {
        let mut tree = Tree {
            branches: Vec::new(),
            open: [root.path.clone()].into(),
            cursor: None,
            column: Column::Size,
            descending: true,
            scroll: UniformListScrollHandle::new(),
        };
        tree.unfold(root);
        tree
    }

    /// Refait les lignes : la mesure, le tri ou un pli a changé.
    pub fn unfold(&mut self, root: &Node) {
        self.branches.clear();
        self.add(root, root.size, 0);
    }

    fn add(&mut self, node: &Node, whole: u64, depth: usize) {
        let crumbs = node.crumbs();
        let open = (!node.children.is_empty()).then(|| self.open.contains(&node.path));
        self.branches.push(Branch {
            path: node.path.clone(),
            name: if depth == 0 { folder_name(&node.path) } else { node.name.clone() }.into(),
            kind: node.kind,
            size: node.size,
            files: node.files,
            folders: node.folders,
            newest: node.newest,
            depth,
            share: node.size as f32 / whole.max(1) as f32,
            open,
            crumbs,
        });
        if open != Some(true) {
            return;
        }
        let mut children: Vec<&Node> = node.children.iter().collect();
        // La mesure donne déjà les plus gros d'abord.
        if (self.column, self.descending) != (Column::Size, true) {
            children.sort_by(|a, b| {
                let order = self.compare(a, b);
                if self.descending { order.reverse() } else { order }
            });
        }
        for child in children {
            self.add(child, node.size, depth + 1);
        }
    }

    fn compare(&self, a: &Node, b: &Node) -> Ordering {
        match self.column {
            Column::Name => natural(&a.name, &b.name),
            Column::Size => a.size.cmp(&b.size),
            Column::Files => a.files.cmp(&b.files),
            Column::Folders => a.folders.cmp(&b.folders),
            Column::Modified => a.newest.cmp(&b.newest),
        }
    }

    pub fn sort_by(&mut self, column: Column, root: &Node) {
        self.descending = if self.column == column { !self.descending } else { column != Column::Name };
        self.column = column;
        self.unfold(root);
    }

    pub fn toggle(&mut self, path: &Path, root: &Node) {
        if !self.open.remove(path) {
            self.open.insert(path.to_path_buf());
        }
        self.unfold(root);
    }

    /// Déplie jusqu'à cet élément et y pose le curseur.
    pub fn reveal(&mut self, path: &Path, root: &Node) {
        let above = path.ancestors().skip(1).take_while(|above| above.starts_with(&root.path));
        let closed: Vec<PathBuf> = above.filter(|above| !self.open.contains(*above)).map(Path::to_path_buf).collect();
        if !closed.is_empty() {
            self.open.extend(closed);
            self.unfold(root);
        }
        self.cursor = Some(path.to_path_buf());
        if let Some(at) = self.position() {
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    pub fn position(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        self.branches.iter().position(|branch| !branch.crumbs && branch.path == *cursor)
    }

    /// La ligne à `delta` lignes du curseur.
    pub fn step(&self, delta: isize) -> Option<PathBuf> {
        let last = self.branches.len().checked_sub(1)?;
        let to = self.position().map_or(0, |at| at.saturating_add_signed(delta).min(last));
        // Les miettes ne se choisissent pas : on passe par-dessus.
        let down = || self.branches[to..].iter().find(|branch| !branch.crumbs);
        let up = || self.branches[..=to].iter().rev().find(|branch| !branch.crumbs);
        let found = if delta > 0 { down().or_else(up) } else { up().or_else(down) };
        found.map(|branch| branch.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carte::tests::node;
    use core::prelude::v1::test;

    #[test]
    fn the_tree_unfolds_down_to_what_is_shown_and_sorts() {
        let deep = node("a\\b", 60, vec![node("a\\b\\x", 50, vec![]), node("a\\b\\w", 10, vec![])]);
        let root = node("", 100, vec![node("a", 60, vec![deep]), node("c", 40, vec![])]);
        let mut tree = Tree::new(&root);
        let names = |tree: &Tree| tree.branches.iter().map(|b| b.name.to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(&tree), "D: a c");
        assert_eq!((tree.branches[1].open, tree.branches[2].open, tree.branches[2].share), (Some(false), None, 0.4));
        tree.reveal(Path::new("D:\\a\\b\\w"), &root);
        assert_eq!((names(&tree).as_str(), tree.position()), ("D: a b x w c", Some(4)));
        assert_eq!(tree.step(1), Some("D:\\c".into()));
        assert_eq!(tree.step(isize::MAX), Some("D:\\c".into()));
        tree.sort_by(Column::Name, &root);
        assert_eq!(names(&tree), "D: a b w x c");
        tree.toggle(Path::new("D:\\a"), &root);
        assert_eq!((names(&tree).as_str(), tree.position()), ("D: a c", None));
    }
}
