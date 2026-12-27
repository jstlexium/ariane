//! La palette : aller quelque part, faire quelque chose ou taper un chemin, sans quitter le clavier.

use std::path::{Path, PathBuf};

use ariane_core::entree::{self, Entry, Kind};
use ariane_core::visites::fuzzy;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::folder_name;
use crate::icones;
use crate::reglages::Settings;
use crate::theme::palette;
use crate::*;

const ROW: f32 = 36.;
const MAX_ROWS: usize = 200;

#[derive(Clone)]
enum Item {
    Go(PathBuf, String),
    /// Fichier du dossier affiché ou d'un chemin tapé.
    Show(PathBuf, Kind),
    Do(&'static Command),
}

impl Item {
    fn name(&self) -> String {
        match self {
            Item::Go(_, name) => name.clone(),
            other => other.text(),
        }
    }

    fn text(&self) -> String {
        match self {
            Item::Go(path, name) => format!("{name} {}", path.display()),
            Item::Show(path, _) => folder_name(path),
            Item::Do(command) => command.label.into(),
        }
    }
}

pub enum Chosen {
    Go(PathBuf),
    /// Montrer ce fichier dans son dossier.
    Show(PathBuf),
    Do(Box<dyn Action>),
    Nothing,
}

pub struct Palette {
    input: Entity<InputState>,
    /// Proposé quel que soit le texte : lieux, commandes, contenu du dossier.
    known: Vec<Item>,
    /// Les premiers de `known` se cherchent aussi par leur chemin. Dans le dossier ouvert, il est commun à tous.
    known_folders: usize,
    /// Contenu du dossier dont le chemin est tapé.
    typed: Option<(PathBuf, Vec<Entry>)>,
    shown: Vec<Item>,
    at: usize,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<Chosen> for Palette {}

impl Palette {
    pub fn new(text: String, here: &[Entry], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Un dossier, un fichier, une commande ou un chemin")
                .default_value(text)
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::Change => this.search(cx),
            InputEvent::PressEnter { .. } => this.choose(this.at, cx),
            _ => {}
        });
        let mut known: Vec<Item> = Vec::new();
        let mut add = |path: &Path, name: String| {
            if !known.iter().any(|item| matches!(item, Item::Go(known, _) if known == path)) {
                known.push(Item::Go(path.into(), name));
            }
        };
        let places = cx.global::<Lieux>();
        // Un dossier souvent ouvert mais effacé depuis ne sert plus à rien.
        let visited = places.visits.best(ariane_core::ops::now()).into_iter().take(60).filter(|path| path.is_dir());
        visited.for_each(|path| add(path, folder_name(path)));
        Settings::get(cx).pins.iter().for_each(|path| add(path, folder_name(path)));
        places.folders.iter().for_each(|(name, path)| add(path, name.to_string()));
        places
            .drives
            .iter()
            .for_each(|drive| add(&drive.path, format!("{} {}", folder_name(&drive.path), drive.label)));
        known.extend(COMMANDS.iter().filter(|c| !matches!(c.keys, "escape" | "ctrl-k")).map(Item::Do));
        let known_folders = known.len();
        let here = here
            .iter()
            .filter(|entry| !known.iter().any(|item| matches!(item, Item::Go(path, _) if *path == entry.path)));
        let here: Vec<Item> = here
            .map(|entry| match entry.is_dir() {
                true => Item::Go(entry.path.clone(), entry.name.clone()),
                false => Item::Show(entry.path.clone(), entry.kind),
            })
            .collect();
        known.extend(here);
        let mut palette = Palette {
            input,
            known,
            known_folders,
            typed: None,
            shown: Vec::new(),
            at: 0,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        };
        palette.search(cx);
        palette
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().trim_matches('"').to_string();
        self.at = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
        let Some((dir, start)) = split_path(&text) else {
            let found = if text.is_empty() {
                (0..self.known.len()).collect()
            } else {
                let names: Vec<String> = self.known.iter().map(Item::name).collect();
                let mut found = fuzzy(&text, &names);
                let paths: Vec<_> = self.known[..self.known_folders].iter().map(Item::text).collect();
                let by_path: Vec<usize> = fuzzy(&text, &paths).into_iter().filter(|i| !found.contains(i)).collect();
                found.extend(by_path);
                found
            };
            self.shown = found.into_iter().take(MAX_ROWS).map(|i| self.known[i].clone()).collect();
            return;
        };
        if self.typed.as_ref().is_some_and(|(known, _)| *known == dir) {
            return self.complete(&start);
        }
        self.shown.clear();
        // Un partage réseau peut mettre du temps à répondre : la lecture se fait à part.
        cx.spawn(async move |this, cx| {
            let entries = cx
                .background_spawn({
                    let dir = dir.clone();
                    async move {
                        let mut entries = entree::read_dir(&dir).unwrap_or_default();
                        entries.sort_by(|a, b| entree::compare(a, b, Default::default(), |e| e.size));
                        entries
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let text = this.input.read(cx).value().trim().trim_matches('"').to_string();
                // Le texte a pu changer entre-temps.
                if let Some((now, start)) = split_path(&text)
                    && now == dir
                {
                    this.typed = Some((dir, entries));
                    this.complete(&start);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn complete(&mut self, start: &str) {
        let Some((dir, entries)) = &self.typed else { return };
        let start = ariane_core::fold_str(start);
        self.shown.clear();
        if start.is_empty() && dir.is_dir() {
            self.shown.push(Item::Go(dir.clone(), folder_name(dir)));
        }
        let found = entries.iter().filter(|entry| ariane_core::fold_str(&entry.name).starts_with(&start));
        self.shown.extend(found.take(MAX_ROWS).map(|entry| match entry.is_dir() {
            true => Item::Go(entry.path.clone(), entry.name.clone()),
            false => Item::Show(entry.path.clone(), entry.kind),
        }));
    }

    fn choose(&mut self, at: usize, cx: &mut Context<Self>) {
        cx.emit(match self.shown.get(at) {
            Some(Item::Go(path, _)) => Chosen::Go(path.clone()),
            Some(Item::Show(path, _)) => Chosen::Show(path.clone()),
            Some(Item::Do(command)) => Chosen::Do((command.action)()),
            None => return,
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.shown.len().saturating_sub(1);
        match event.keystroke.key.as_str() {
            "down" => self.at = (self.at + 1).min(last),
            "up" => self.at = self.at.saturating_sub(1),
            "pagedown" => self.at = (self.at + 8).min(last),
            "pageup" => self.at = self.at.saturating_sub(8),
            "escape" => cx.emit(Chosen::Nothing),
            // Compléter le chemin avec la ligne choisie.
            "tab" => {
                let text = match self.shown.get(self.at) {
                    Some(Item::Go(path, _)) => format!("{}\\", path.to_string_lossy().trim_end_matches('\\')),
                    Some(Item::Show(path, _)) => path.to_string_lossy().into_owned(),
                    _ => return cx.stop_propagation(),
                };
                let end = text.len();
                self.input.update(cx, |input, cx| {
                    input.set_value(text, window, cx);
                    input.set_selected_range(end..end, cx);
                });
                self.search(cx);
            }
            _ => return,
        }
        self.scroll.scroll_to_item(self.at, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let (icon, name, detail) = match self.shown.get(at)? {
            Item::Go(path, name) => {
                let icon = icones::draw(icones::FOLDER, 18., cx).into_any_element();
                (icon, name.clone(), path.to_string_lossy().into_owned())
            }
            Item::Show(path, kind) => {
                let name = folder_name(path);
                (icones::file(*kind, &name, 18., cx).into_any_element(), name, kind.label().to_string())
            }
            Item::Do(command) => {
                let icon = Icon::new(IconName::ChevronRight).size(px(18.)).flex_none().text_color(p.accent);
                (icon.into_any_element(), command.label.to_string(), keys_in_french(command.keys))
            }
        };
        let current = at == self.at;
        let row = div()
            .id(("choix", at))
            .size_full()
            .rounded(px(8.))
            .px_3()
            .gap_3()
            .flex()
            .items_center()
            .when(current, |row| row.bg(p.select))
            .when(!current, |row| row.hover(|style| style.bg(p.hover)))
            .child(icon)
            .child(div().flex_none().max_w(px(330.)).truncate().child(name))
            .child(div().flex_1().min_w_0().truncate().text_right().text_size(px(12.)).text_color(p.ink3).child(detail))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(at, cx)));
        Some(div().h(px(ROW)).w_full().px_2().child(row).into_any_element())
    }
}

/// Un chemin tapé, coupé en dossier et début de nom. `None` si le texte n'est pas un chemin.
fn split_path(text: &str) -> Option<(PathBuf, String)> {
    let mut text = text.replace('/', "\\");
    if let Some(rest) = text.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with('\\')) {
        text = format!("{}{rest}", std::env::var("USERPROFILE").ok()?);
    }
    if let Some((name, rest)) = text.strip_prefix('%').and_then(|rest| rest.split_once('%')) {
        text = format!("{}{rest}", std::env::var(name).ok()?);
    }
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    // « \\serveur » seul ne se lit pas : il faut au moins un partage.
    let share = text.strip_prefix(r"\\").is_some_and(|rest| rest.contains('\\'));
    if !drive && !share {
        return None;
    }
    if bytes.len() == 2 {
        text.push('\\');
    }
    let cut = text.rfind('\\')?;
    let dir = &text[..cut];
    let dir = if dir.len() == 2 { format!("{dir}\\") } else { dir.to_string() };
    Some((dir.into(), text[cut + 1..].to_string()))
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let count = self.shown.len();
        let height = ROW * count.min(11) as f32;
        div()
            .w(px(660.))
            .rounded(px(14.))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .shadow_lg()
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(p.ink)
            .capture_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .px_3()
                    .h(px(48.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(p.line)
                    .child(Input::new(&self.input).appearance(false).text_size(px(15.))),
            )
            .child(
                uniform_list(
                    "choix",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .h(px(height)),
            )
            .child(div().h_2())
            .when(count == 0, |view| view.child(div().p_4().text_color(p.ink2).child("Rien ne correspond.")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` apporte aussi un `test`, qui masquerait celui de Rust.
    use core::prelude::v1::test;

    #[test]
    fn typed_paths_are_split_and_the_rest_is_left_to_the_search() {
        let split = |text: &str| split_path(text).map(|(dir, start)| (dir.to_string_lossy().into_owned(), start));
        assert_eq!(split("C:"), Some((r"C:\".into(), "".into())));
        assert_eq!(split(r"C:\Us"), Some((r"C:\".into(), "Us".into())));
        assert_eq!(split("C:/Users/Pub"), Some((r"C:\Users".into(), "Pub".into())));
        assert_eq!(split(r"\\nas\photos\é"), Some((r"\\nas\photos".into(), "é".into())));
        assert_eq!(split(r"\\nas"), None);
        assert_eq!(split("photos"), None);
        assert_eq!(split("~nom"), None);
        assert!(split(r"~\").is_some() && split("%TEMP%\\a").is_some());
    }
}
