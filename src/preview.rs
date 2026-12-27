//! L'aperçu : ce qu'est le fichier choisi, ou de quoi se compose un dossier ou une sélection.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use ariane_core::entree::{Entry, Kind, human_date, human_size};
use ariane_core::tailles::{self, Node};
use ariane_core::{Stop, win};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::{SizeCache, folder_name};
use crate::icones;
use crate::theme::{kind_color, palette};
use crate::*;

const MAX_TEXT: u64 = 256 << 10;

pub struct Preview {
    /// Dossier affiché, titre de l'aperçu quand rien n'est choisi.
    folder: PathBuf,
    entries: Vec<Entry>,
    chosen: bool,
    text: Option<Entity<EditorState>>,
    /// Le texte est plus long que ce qui est montré.
    cut: bool,
    /// Lignes affichées une fois repliées, pour un cadre à leur mesure.
    lines: usize,
    tree: Option<Node>,
    /// Programmes qui tiennent le fichier ouvert, une fois demandés.
    lockers: Option<Vec<String>>,
    asking: bool,
    pub large: bool,
    generation: u64,
    stop: Stop,
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            folder: PathBuf::new(),
            entries: Vec::new(),
            chosen: false,
            text: None,
            cut: false,
            lines: 0,
            tree: None,
            lockers: None,
            asking: false,
            large: false,
            generation: 0,
            stop: Stop::default(),
        }
    }

    /// `chosen` : la sélection. Sinon, `entries` est tout le dossier.
    pub fn show(
        &mut self,
        folder: &Path,
        entries: Vec<Entry>,
        chosen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let same = |a: &Entry, b: &Entry| a.path == b.path && a.modified == b.modified && a.size == b.size;
        let unchanged = self.chosen == chosen
            && self.folder == folder
            && self.entries.len() == entries.len()
            && self.entries.iter().zip(&entries).all(|(a, b)| same(a, b));
        if unchanged {
            return;
        }
        self.stop.stop();
        self.stop = Stop::default();
        self.generation += 1;
        (self.text, self.tree, self.lockers, self.cut, self.asking) = (None, None, None, false, false);
        (self.folder, self.entries, self.chosen) = (folder.into(), entries, chosen);
        let [one] = self.entries.as_slice() else { return };
        if !chosen || one.cloud {
            return;
        }
        let (generation, stop, entry) = (self.generation, self.stop.clone(), one.clone());
        cx.spawn_in(window, async move |this, cx| {
            // En parcourant la liste au clavier, seul l'élément où l'on s'arrête est lu.
            cx.background_executor().timer(Duration::from_millis(120)).await;
            if stop.stopped() {
                return;
            }
            if entry.is_dir() {
                let tree =
                    cx.background_spawn(async move { tailles::scan(&entry.path, 1, &stop, &AtomicU64::new(0)) }).await;
                let _ = this.update(cx, |this, cx| {
                    if this.generation == generation {
                        if let Some(tree) = &tree {
                            cx.global_mut::<SizeCache>().0.insert(tree.path.clone(), tree.size);
                        }
                        this.tree = tree;
                        cx.notify();
                    }
                });
                return;
            }
            if images::has_picture(&entry) || matches!(entry.kind, Kind::Audio | Kind::Archive) {
                return;
            }
            let language = entry.extension().to_string();
            let read = cx.background_spawn(async move { read_text(&entry.path) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                if let Some((text, cut)) = read {
                    this.lines = text.lines().map(|line| line.chars().count() / 36 + 1).sum();
                    this.text = Some(cx.new(|cx| {
                        let mut editor = EditorState::new(window, cx)
                            .language(language)
                            .line_number(false)
                            .folding(false)
                            .soft_wrap(true);
                        editor.set_value(text, window, cx);
                        editor
                    }));
                    this.cut = cut;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_lockers(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.entries.first().map(|entry| entry.path.clone()) else { return };
        self.asking = true;
        cx.notify();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { win::lockers(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    (this.lockers, this.asking) = (Some(found), false);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn picture(&self, entry: &Entry, cx: &mut App) -> AnyElement {
        let height = if self.large { relative(1.).into() } else { Length::from(px(230.)) };
        let image = images::get(entry, images::LARGE, cx);
        let app = entry.kind == Kind::App;
        div()
            .w_full()
            .h(height)
            .flex()
            .items_center()
            .justify_center()
            .child(match image {
                Some(image) if app => img(image).size(px(64.)).into_any_element(),
                Some(image) => img(image).size_full().object_fit(ObjectFit::ScaleDown).into_any_element(),
                None => {
                    icones::file(entry.kind, &entry.name, if self.large { 160. } else { 104. }, cx).into_any_element()
                }
            })
            .into_any_element()
    }

    /// Part de chaque nature, ou de chaque sous-dossier : (nom, nature, taille, nombre).
    fn shares(&self, cx: &App) -> Vec<(String, Kind, u64, u64)> {
        if let Some(tree) = &self.tree {
            return tree.children.iter().take(10).map(|n| (n.name.clone(), n.kind, n.size, n.files)).collect();
        }
        let sizes = &cx.global::<SizeCache>().0;
        let mut shares: Vec<(String, Kind, u64, u64)> = Vec::new();
        for entry in &self.entries {
            let size = if entry.is_dir() { sizes.get(&entry.path).copied().unwrap_or(0) } else { entry.size };
            match shares.iter_mut().find(|share| share.1 == entry.kind) {
                Some(share) => (share.2, share.3) = (share.2 + size, share.3 + 1),
                None => shares.push((entry.kind.label().into(), entry.kind, size, 1)),
            }
        }
        shares.sort_by_key(|share| std::cmp::Reverse((share.2, share.3)));
        shares
    }

    fn share_rows(&self, cx: &App) -> Vec<AnyElement> {
        let p = palette(cx);
        let shares = self.shares(cx);
        let largest = shares.iter().map(|share| share.2).max().unwrap_or(0).max(1);
        let counted = self.tree.is_none();
        shares
            .into_iter()
            .map(|(name, kind, size, count)| {
                div()
                    .w_full()
                    .py(px(5.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .gap_2()
                                    .child(div().min_w_0().truncate().child(name))
                                    .when(counted, |name| {
                                        name.child(div().text_color(p.ink3).child(count.to_string()))
                                    }),
                            )
                            .child(div().flex_none().text_color(p.ink2).child(match size {
                                0 => String::new(),
                                _ => human_size(size),
                            })),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .w(relative((size as f32 / largest as f32).max(0.01)))
                            .bg(kind_color(kind, cx)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn facts(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let size = match (&self.tree, entry.is_dir()) {
            (Some(tree), _) => format!("{} dans {} fichiers", human_size(tree.size), tree.files),
            (None, true) if entry.cloud => "En ligne seulement".into(),
            (None, true) => "Mesure en cours…".into(),
            (None, false) => human_size(entry.size),
        };
        let kind = match entry.extension() {
            _ if entry.is_dir() => "Dossier".to_string(),
            "" => entry.kind.label().into(),
            ext => format!("{}, {}", entry.kind.label(), ext.to_uppercase()),
        };
        let mut facts = vec![("Nature", kind), ("Taille", size)];
        let date = if entry.origin.is_some() { "Supprimé" } else { "Modifié" };
        facts.extend(entry.modified.map(|time| (date, human_date(time))));
        facts.extend(entry.created.map(|time| ("Créé", human_date(time))));
        let origin = entry.origin.as_ref().and_then(|origin| origin.parent());
        facts.extend(origin.map(|folder| ("Origine", folder.to_string_lossy().into_owned())));
        if entry.cloud {
            facts.push(("Contenu", "En ligne seulement".into()));
        }
        let rows = facts.into_iter().map(|(name, value)| {
            div()
                .flex()
                .gap_3()
                .child(div().w(px(64.)).flex_none().text_color(p.ink3).child(name))
                .child(div().flex_1().min_w_0().child(value))
        });
        div().flex().flex_col().gap(px(5.)).children(rows).into_any_element()
    }

    fn who(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        match &self.lockers {
            None => Button::new("qui")
                .label("Qui utilise ce fichier ?")
                .small()
                .outline()
                .loading(self.asking)
                .on_click(cx.listener(|this, _, _, cx| this.ask_lockers(cx)))
                .into_any_element(),
            Some(names) if names.is_empty() => {
                div().text_color(p.ink2).child("Aucun programme ne le tient ouvert.").into_any_element()
            }
            Some(names) => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_color(p.ink2).child("Tenu ouvert par"))
                .children(names.iter().map(|name| div().font_weight(FontWeight::SEMIBOLD).child(name.clone())))
                .into_any_element(),
        }
    }

    fn body(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        if entry.is_dir() {
            return div().w_full().children(self.share_rows(cx)).into_any_element();
        }
        match &self.text {
            Some(text) => {
                let view = Editor::new(text).readonly(true).appearance(false).text_size(px(12.));
                div()
                    .w_full()
                    .when(self.large, |view| view.h_full())
                    .when(!self.large, |view| view.h(px((self.lines as f32 * 18. + 24.).min(380.))))
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(view.h(relative(1.))))
                    .when(self.cut, |view| {
                        let note = format!("Seuls les premiers {} sont montrés.", human_size(MAX_TEXT));
                        view.child(div().pt_1().text_size(px(12.)).text_color(p.ink3).child(note))
                    })
                    .into_any_element()
            }
            None => self.picture(entry, cx),
        }
    }
}

/// Début du fichier, s'il ressemble à du texte.
fn read_text(path: &Path) -> Option<(String, bool)> {
    let mut bytes = Vec::new();
    let mut file = std::fs::File::open(path).ok()?;
    (&mut file).take(MAX_TEXT + 1).read_to_end(&mut bytes).ok()?;
    let cut = bytes.len() as u64 > MAX_TEXT;
    bytes.truncate(MAX_TEXT as usize);
    if bytes.is_empty() {
        return None;
    }
    if let [0xFF, 0xFE, rest @ ..] = bytes.as_slice() {
        let units: Vec<u16> = rest.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        return Some((String::from_utf16_lossy(&units), cut));
    }
    if bytes.iter().take(8 << 10).any(|byte| *byte == 0) {
        return None;
    }
    Some((String::from_utf8_lossy(&bytes).replace('\r', ""), cut))
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let one = if self.chosen && self.entries.len() == 1 { self.entries.first().cloned() } else { None };
        let title = match &one {
            Some(entry) => entry.name.clone(),
            None if self.chosen => format!("{} éléments choisis", self.entries.len()),
            None if self.folder.as_os_str().is_empty() => "Accueil".into(),
            None => folder_name(&self.folder),
        };
        let title = div().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(title);
        let base = div().size_full().text_size(px(13.)).text_color(p.ink);
        if self.large {
            let Some(entry) = one else {
                return base.p_6().child(title).children(self.share_rows(cx)).into_any_element();
            };
            let size = if entry.is_dir() { self.tree.as_ref().map(|tree| tree.size) } else { Some(entry.size) };
            let facts: Vec<_> = size.map(human_size).into_iter().chain(entry.modified.map(human_date)).collect();
            let facts = facts.join(", ");
            return base
                .p_5()
                .gap_4()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_baseline()
                        .gap_4()
                        .child(title.min_w_0().truncate())
                        .child(div().flex_none().text_color(p.ink2).child(facts)),
                )
                .child(div().flex_1().min_h_0().w_full().child(self.body(&entry, cx)))
                .into_any_element();
        }
        base.id("apercu")
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .flex()
            .flex_col()
            .map(|panel| match &one {
                Some(entry) => panel
                    .when(!entry.is_dir(), |panel| panel.child(self.body(entry, cx)))
                    .child(title)
                    .child(self.facts(entry, cx))
                    .when(entry.is_dir(), |panel| panel.child(self.body(entry, cx)))
                    .when(!entry.is_dir() && !entry.cloud, |panel| panel.child(div().child(self.who(cx)))),
                None => panel
                    .child(title)
                    .when(self.entries.is_empty(), |panel| {
                        panel.child(div().text_color(p.ink2).child("Choisis un fichier pour le voir ici."))
                    })
                    .children(self.share_rows(cx)),
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` apporte aussi un `test`, qui masquerait celui de Rust.
    use core::prelude::v1::test;

    #[test]
    fn text_is_told_from_binary() {
        let dir = std::env::temp_dir().join(format!("ariane-apercu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |bytes: &[u8]| {
            std::fs::write(dir.join("f"), bytes).unwrap();
            read_text(&dir.join("f"))
        };
        assert_eq!(read("é\r\nb".as_bytes()), Some(("é\nb".into(), false)));
        assert_eq!(read(b"MZ\0\0"), None);
        assert_eq!(read(b"\xFF\xFEa\0b\0"), Some(("ab".into(), false)));
        assert!(read(&vec![b'a'; MAX_TEXT as usize + 5]).unwrap().1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
