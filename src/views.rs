//! Ce qu'un onglet dessine : le fil du chemin, la liste, la grille, les colonnes, l'accueil.

use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ariane_core::archives;
use ariane_core::entree::{Entry, Kind, SortKey, human_date, human_size};
use ariane_core::git::Change;
use ariane_core::tailles::Rect;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::{Browser, Place, SizeCache, folder_name};
use crate::reglages::{Settings, View};
use crate::theme::{gauge, kind_color, palette};
use crate::*;

pub const ROW: Pixels = px(34.);
pub const TILE_WIDTH: f32 = 128.;
pub const TILE_HEIGHT: Pixels = px(142.);
/// Vide entre deux rangées de la grille.
pub const TILE_GAP: f32 = 6.;

/// Fichiers glissés. La liste est remplie au début du geste, pas à chaque image affichée.
#[derive(Clone)]
pub struct Dragged {
    from: Option<(WeakEntity<Browser>, PathBuf)>,
    paths: Rc<RefCell<Vec<PathBuf>>>,
}

impl Dragged {
    /// Une ligne : si elle est choisie, tout ce qui est choisi part avec elle.
    pub fn row(browser: WeakEntity<Browser>, path: PathBuf) -> Dragged {
        Dragged { from: Some((browser, path)), paths: Rc::default() }
    }

    pub fn of(paths: Vec<PathBuf>) -> Dragged {
        Dragged { from: None, paths: Rc::new(RefCell::new(paths)) }
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.paths.borrow().clone()
    }

    /// Étiquette qui suit le pointeur.
    pub fn start(&self, cx: &mut App) -> Entity<Chip> {
        if let Some((browser, path)) = &self.from
            && let Some(browser) = browser.upgrade()
        {
            let browser = browser.read(cx);
            let whole = browser.selected.contains(path);
            *self.paths.borrow_mut() = if whole { browser.chosen_paths() } else { vec![path.clone()] };
        }
        let label = match self.paths.borrow().as_slice() {
            [one] => folder_name(one),
            many => format!("{} éléments", many.len()),
        };
        cx.new(|_| Chip(label.into()))
    }
}

pub struct Chip(SharedString);

impl Render for Chip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div().pl_4().pt_4().child(
            div()
                .px_3()
                .py_1()
                .rounded(px(8.))
                .bg(p.fil)
                .text_color(p.on_ink())
                .text_size(px(13.))
                .child(self.0.clone()),
        )
    }
}

/// Un endroit où l'on peut déposer des fichiers, venus d'Ariane ou d'une autre application.
pub trait DropTarget: InteractiveElement + Sized {
    fn drop_into(self, dest: PathBuf, cx: &mut Context<Browser>) -> Self {
        let p = palette(cx);
        let to = dest.clone();
        self.drag_over::<Dragged>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                cx.stop_propagation();
                this.drop_here(&dragged.paths(), dest.clone(), window, cx);
            }))
            .on_drop(cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                this.drop_here(dropped.paths(), to.clone(), window, cx);
            }))
    }
}
impl<E: InteractiveElement> DropTarget for E {}

/// Icône et couleur d'un dossier personnel de Windows.
pub fn known_icon(name: &str, cx: &App) -> (IconName, Hsla) {
    let (icon, kind) = match name {
        "Bureau" => (IconName::Monitor, Kind::App),
        "Téléchargements" => (IconName::Download, Kind::Audio),
        "Images" => (IconName::Image, Kind::Image),
        "Vidéos" => (IconName::Clapperboard, Kind::Video),
        "Musique" => (IconName::Music, Kind::Archive),
        _ => (IconName::FileText, Kind::Document),
    };
    (icon, kind_color(kind, cx))
}

/// Bouton-icône discret, avec son nom en bulle.
pub fn icon_button(id: impl Into<ElementId>, icon: IconName, name: &'static str, on: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_color(if on { p.ink } else { p.ink3 })
        .when(on, |button| button.bg(p.hover))
        .hover(|style| style.bg(p.hover).text_color(p.ink))
        .child(Icon::new(icon).size(px(16.)))
        .aria_label(name)
        .tooltip(move |window, cx| component::tooltip::Tooltip::new(name).build(window, cx))
}

/// Cadre d'un choix parmi quelques vues, rempli de `segment`.
pub fn segments(p: theme::Palette) -> Div {
    div().flex_none().p(px(2.)).gap(px(2.)).flex().items_center().rounded(px(9.)).bg(p.hover)
}

pub fn segment(
    id: &'static str,
    icon: IconName,
    label: Option<&'static str>,
    on: bool,
    p: theme::Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .px_2()
        .gap(px(6.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(7.))
        .text_size(px(13.))
        .text_color(if on { p.on_ink() } else { p.ink2 })
        .when(on, |segment| segment.bg(p.accent).font_weight(FontWeight::MEDIUM))
        .when(!on, |segment| segment.hover(|style| style.bg(p.hover).text_color(p.ink)))
        .child(Icon::new(icon).size(px(15.)))
        .children(label)
        .aria_label(id)
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", grouped(n), if n < 2 { one } else { many })
}

/// `215980` devient `215 980`, avec des espaces qui ne passent pas à la ligne.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            text.push('\u{202f}');
        }
        text.push(digit);
    }
    text
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let here = self.folder().map(Path::to_path_buf);
        let body = match (&self.place, self.view) {
            (Place::Home, _) => self.home(cx),
            (Place::Settings, _) => self.settings_page(cx),
            _ if self.error.is_some() => self.message(IconName::FolderX, self.error.clone().unwrap(), cx),
            _ if self.in_space() => self.space_view(cx),
            _ if self.loading => div().size_full().into_any_element(),
            _ if self.shown.is_empty() && self.search.as_ref().is_none_or(|s| !s.running) => self.empty(cx),
            (_, View::Grid) => self.grid(cx),
            (Place::Folder(_), View::Columns) if self.search.is_none() => self.columns_view(cx),
            _ => self.list(cx),
        };
        let this = cx.entity().downgrade();
        let area = cx.entity().downgrade();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .text_color(p.ink)
            .child(self.path_bar(window, cx))
            .children(if self.in_space() { None } else { self.drive_header(cx) })
            .when(self.place == Place::Bin, |view| view.child(self.bin_header(cx)))
            .child(
                div()
                    .id("corps")
                    // Pendant qu'on écrit un nom ou cherche un paramètre, Espace ou Suppr ne sont plus des raccourcis.
                    .key_context(if self.renaming.is_some() || self.place == Place::Settings {
                        "Renommage"
                    } else {
                        "Fichiers"
                    })
                    .track_focus(&self.focus)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .on_key_down(cx.listener(Self::type_to_filter))
                    .capture_any_mouse_down(cx.listener(|this, _, _, _| (this.hit, this.swept) = (false, false)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            if !std::mem::take(&mut this.hit) {
                                this.start_lasso(event, cx);
                                if !event.modifiers.modified() {
                                    this.select_none(cx);
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            if !std::mem::take(&mut this.hit) {
                                this.select_none(cx);
                            }
                        }),
                    )
                    .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_cursor(-this.stride(), false, cx)))
                    .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_cursor(this.stride(), false, cx)))
                    .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.move_cursor(-this.stride(), true, cx)))
                    .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.move_cursor(this.stride(), true, cx)))
                    .on_action(cx.listener(|this, _: &MoveLeft, window, cx| match this.view {
                        View::Columns => this.go_up(window, cx),
                        View::Grid => this.move_cursor(-1, false, cx),
                        View::Map if this.in_space() => this.fold_or_step(false, cx),
                        _ => {}
                    }))
                    .on_action(cx.listener(|this, _: &MoveRight, window, cx| match this.view {
                        View::Columns => {
                            if this.cursor.and_then(|c| this.at(c)).is_some_and(Entry::is_dir) {
                                this.open(this.cursor.unwrap(), window, cx)
                            }
                        }
                        View::Grid => this.move_cursor(1, false, cx),
                        View::Map if this.in_space() => this.fold_or_step(true, cx),
                        _ => {}
                    }))
                    .on_action(cx.listener(|this, _: &PageUp, _, cx| this.move_cursor(-15 * this.stride(), false, cx)))
                    .on_action(cx.listener(|this, _: &PageDown, _, cx| this.move_cursor(15 * this.stride(), false, cx)))
                    .on_action(cx.listener(|this, _: &MoveFirst, _, cx| this.move_cursor(isize::MIN, false, cx)))
                    .on_action(cx.listener(|this, _: &MoveLast, _, cx| this.move_cursor(isize::MAX, false, cx)))
                    .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
                    .on_action(cx.listener(|this, _: &Open, window, cx| this.open_chosen(window, cx)))
                    .on_action(cx.listener(|this, _: &Escape, window, cx| {
                        // Pendant un renommage, Échap garde l'ancien nom.
                        if !this.cancel_rename(window, cx) {
                            this.escape(window, cx);
                        }
                    }))
                    .when_some(here, |body, here| body.drop_into(here, cx))
                    .child(body)
                    .child(
                        // Mesure la place disponible, pour la grille et la carte.
                        canvas(
                            move |bounds, _, cx| {
                                let _ = area.update(cx, |this, cx| {
                                    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                                    if (this.map_area.w, this.map_area.h) != (w, h) {
                                        this.map_area = Rect { x: 0., y: 0., w, h };
                                        cx.notify();
                                    }
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(self.lasso_layer(p, cx))
                    .context_menu(move |menu, window, cx| match this.upgrade() {
                        Some(browser) => crate::menus::files(menu, &browser, window, cx),
                        None => menu,
                    }),
            )
            .when(!matches!(self.place, Place::Home | Place::Settings), |view| view.child(self.status(cx)))
    }
}

impl Browser {
    /// Pas vertical : une ligne de la grille vaut plusieurs éléments.
    fn stride(&self) -> isize {
        if self.view == View::Grid { self.columns.max(1) as isize } else { 1 }
    }

    /// Un volet étroit garde le nom et la taille ; la date et le type reviennent avec la place.
    fn roomy(&self) -> (bool, bool) {
        (self.map_area.w > 460., self.map_area.w > 640.)
    }

    fn filter_width(&self) -> f32 {
        (self.map_area.w * 0.34).clamp(120., 236.)
    }

    // ---- Le fil ----

    fn path_bar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let nav = |id,
                   icon,
                   name,
                   enabled: bool,
                   cx: &mut Context<Self>,
                   go: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            icon_button(id, icon, name, false, cx)
                .when(!enabled, |button| button.opacity(0.35))
                .when(enabled, |button| button.on_click(cx.listener(move |this, _, window, cx| go(this, window, cx))))
        };
        let (back, forward, up) = (self.can_go_back(), self.can_go_forward(), self.folder().is_some());
        div()
            .h(px(52.))
            .flex_none()
            .w_full()
            .px_3()
            .gap_1()
            .flex()
            .items_center()
            .child(nav("retour", IconName::ArrowLeft, "Retour (Alt+←)", back, cx, Self::go_back))
            .child(nav("suite", IconName::ArrowRight, "Suivant (Alt+→)", forward, cx, Self::go_forward))
            .child(nav("haut", IconName::ArrowUp, "Remonter (Retour arrière)", up, cx, Self::go_up))
            .child(self.thread(cx))
            .when(!matches!(self.place, Place::Home | Place::Settings), |bar| {
                bar.child(
                    div()
                        .w(px(self.filter_width()))
                        .flex_none()
                        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            // Depuis le filtre, les flèches passent à la liste.
                            match event.keystroke.key.as_str() {
                                "down" => {
                                    this.focus.focus(window, cx);
                                    this.cursor = None;
                                    this.move_cursor(1, false, cx);
                                }
                                "escape" => this.escape(window, cx),
                                _ => return,
                            }
                            cx.stop_propagation();
                        }))
                        .child(
                            Input::new(&self.filter)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).size(px(14.)).text_color(p.ink3)),
                        ),
                )
            })
    }

    /// Le chemin, dessiné comme un fil : un nœud par dossier. Plus loin que la position actuelle,
    /// le fil déjà parcouru reste visible, en pâle.
    fn thread(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let deepest =
            if self.trail.as_os_str().is_empty() { self.folder().unwrap_or(Path::new("")) } else { &self.trail };
        let mut stops: Vec<Place> = archives::steps(deepest)
            .filter(|a| !a.as_os_str().is_empty())
            .map(Place::Folder)
            .chain([Place::Home])
            .collect();
        if matches!(self.place, Place::Bin | Place::Settings) {
            stops = vec![self.place.clone(), Place::Home];
        }
        stops.reverse();
        let here = stops.iter().position(|stop| *stop == self.place).unwrap_or(0);
        // Place disponible : la largeur mesurée moins les boutons et le filtre.
        let mut room = self.map_area.w - self.filter_width() - 130.;
        let width = |stop: &Place| 36. + 7.2 * stop.title().chars().count().min(24) as f32;
        let mut first = here;
        room -= width(&stops[here]);
        while first > 0 && room - width(&stops[first - 1]) > 0. {
            first -= 1;
            room -= width(&stops[first]);
        }
        let mut last = here;
        while last + 1 < stops.len() && room - width(&stops[last + 1]) > 0. {
            last += 1;
            room -= width(&stops[last]);
        }
        let line = move |reached: bool| {
            div().w(px(12.)).h(px(2.)).flex_none().bg(if reached { p.fil } else { p.fil.opacity(0.3) })
        };
        let knots = stops[first..=last].iter().cloned().enumerate().map(|(i, stop)| {
            let at = first + i;
            let (current, reached) = (at == here, at <= here);
            let dest = if let Place::Folder(path) = &stop { Some(path.clone()) } else { None };
            div().flex().flex_none().items_center().when(at > 0, |knot| knot.child(line(reached))).child(
                div()
                    .id(("noeud", at))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(3.))
                    .h(px(26.))
                    .rounded(px(5.))
                    .hover(|style| style.bg(p.hover))
                    .child(
                        div()
                            .size(px(if current { 10. } else { 8. }))
                            .rounded_full()
                            .border_2()
                            .border_color(if reached { p.fil } else { p.fil.opacity(0.35) })
                            .when(current, |dot| dot.bg(p.fil)),
                    )
                    .child(
                        div()
                            .max_w(px(180.))
                            .truncate()
                            .text_color(if current {
                                p.ink
                            } else if reached {
                                p.ink2
                            } else {
                                p.ink3
                            })
                            .when(current, |label| label.font_weight(FontWeight::SEMIBOLD))
                            .child(stop.title()),
                    )
                    .when_some(dest, |knot, dest| knot.drop_into(dest, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go(stop.clone(), window, cx);
                        this.focus.focus(window, cx);
                    })),
            )
        });
        div()
            .id("fil")
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .flex()
            .items_center()
            .pl_2()
            .when(first > 0, |thread| thread.child(div().text_color(p.ink3).child("…")))
            .children(knots.collect::<Vec<_>>())
            .child(
                // Le vide après le fil : cliquer permet de taper un chemin.
                div().id("taper").flex_1().h_full().cursor_text().on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(EditPath), cx);
                }),
            )
    }

    // ---- Liste ----

    pub fn list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let searching = self.search.is_some();
        let p = palette(cx);
        let header = |key: SortKey, label: &'static str, cx: &mut Context<Self>| {
            let active = self.sort.key == key;
            let arrow = if self.sort.descending { IconName::ChevronDown } else { IconName::ChevronUp };
            div()
                .id(label)
                .flex()
                .items_center()
                .gap_1()
                .h_full()
                .text_color(if active { p.ink } else { p.ink3 })
                .hover(|style| style.text_color(p.ink))
                .child(label)
                .when(active, |header| header.child(Icon::new(arrow).size(px(12.))))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(key, cx)))
        };
        let bin = self.place == Place::Bin;
        let wide = searching || bin;
        let place = if bin {
            "Dossier d’origine"
        } else if searching {
            "Dossier"
        } else {
            "Type"
        };
        let (date, kind) = self.roomy();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(30.))
                    .flex_none()
                    .w_full()
                    .px_5()
                    .gap_3()
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    // Trier ne vide pas la sélection.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header(SortKey::Name, "Nom", cx).flex_1().pl(px(if self.unfolds() { 49. } else { 26. })))
                    .when(date, |row| {
                        row.child(header(SortKey::Modified, if bin { "Supprimé" } else { "Date" }, cx).w(px(140.)))
                    })
                    .when(kind, |row| row.child(header(SortKey::Kind, place, cx).w(px(if wide { 220. } else { 90. }))))
                    .child(header(SortKey::Size, "Taille", cx).w(px(110.)).justify_end()),
            )
            .child(self.rows("liste", self.shown.len(), &self.scroll.clone(), cx, |this, range, cx| {
                range.filter_map(|at| this.row(at, true, cx)).collect()
            }))
            .into_any_element()
    }

    pub fn rows(
        &self,
        id: &'static str,
        count: usize,
        scroll: &UniformListScrollHandle,
        cx: &mut Context<Self>,
        render: impl Fn(&mut Self, Range<usize>, &mut Context<Self>) -> Vec<AnyElement> + 'static,
    ) -> Div {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                uniform_list(id, count, cx.processor(move |this, range, _, cx| render(this, range, cx)))
                    .track_scroll(scroll)
                    .size_full(),
            )
            .child(Scrollbar::vertical(scroll))
    }

    fn picture(&self, entry: &Entry, size: Pixels, cx: &mut App) -> AnyElement {
        let wanted = if size > px(48.) { images::TILE } else { images::ICON };
        // En ligne, seules les applications ont une icône propre : le reste se lit à sa couleur.
        let native = size > px(48.) || entry.kind == Kind::App;
        match native.then(|| images::get(entry, wanted, cx)).flatten() {
            Some(image) => img(image).size(size).object_fit(ObjectFit::Contain).rounded(px(3.)).into_any_element(),
            None => {
                let side = f32::from(size);
                icones::file(entry.kind, &entry.name, if side > 48. { side * 0.8 } else { side }, cx).into_any_element()
            }
        }
    }

    /// Une ligne : souris, glisser, dépôt, marque de position.
    fn item(&self, at: usize, entry: &Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let selected = self.selected.contains(&entry.path);
        div()
            .id(("element", at))
            .relative()
            .when(entry.hidden, |item| item.opacity(0.6))
            .when(selected, |item| item.bg(p.select))
            .when(!selected, |item| item.hover(|style| style.bg(p.hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let known = this.at(at).is_some_and(|e| this.selected.contains(&e.path));
                    // À côté du nom d'un élément pas encore choisi, tirer sélectionne au lieu de déplacer.
                    if !std::mem::replace(&mut this.hit, true) && !known {
                        this.start_lasso(event, cx);
                    }
                    if !known && !event.modifiers.modified() {
                        this.click(at, event.modifiers, cx);
                    }
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.click_right(at, cx)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let keys = event.modifiers();
                if this.swept {
                    return;
                }
                if event.click_count() == 2 && !keys.modified() {
                    this.open(at, window, cx);
                    return;
                }
                if keys.modified() || this.selected.len() > 1 {
                    this.click(at, keys, cx);
                }
                // Le premier clic d'un double-clic déplie aussi : attendre le second rendrait chaque clic lent.
                if event.click_count() == 1 && !keys.modified() {
                    this.toggle_fold(at, cx);
                }
            }))
            .when(selected && self.lasso.is_none() && entry.origin.is_none(), |item| {
                item.on_drag(Dragged::row(cx.weak_entity(), entry.path.clone()), |dragged, _, _, cx| dragged.start(cx))
            })
            .when(entry.is_dir() && entry.origin.is_none(), |item| item.drop_into(entry.path.clone(), cx))
    }

    /// L'icône ou le nom : la prise par laquelle un élément se glisse sans être déjà choisi.
    pub fn grip(&self, id: &'static str, path: &Path, part: Div, cx: &mut Context<Self>) -> Stateful<Div> {
        let dragged = Dragged::row(cx.weak_entity(), path.to_path_buf());
        part.id(id)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.hit = true))
            .when(self.place != Place::Bin, |part| part.on_drag(dragged, |dragged, _, _, cx| dragged.start(cx)))
    }

    fn name(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        if let Some((path, input, _)) = &self.renaming
            && *path == entry.path
        {
            return div()
                .flex_1()
                .min_w_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.cancel_rename(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(input).xsmall())
                .into_any_element();
        }
        let name = self.grip("nom", &entry.path, div().min_w_0().truncate().child(entry.name.clone()), cx);
        div().flex_1().min_w_0().flex().child(name).into_any_element()
    }

    fn row(&mut self, at: usize, full: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.at(at)?.clone();
        let p = palette(cx);
        let size = self.size_of(&entry, cx);
        let share = size.filter(|_| self.largest > 0).map_or(0., |size| size as f32 / self.largest as f32);
        let change = self.repo.as_ref().and_then(|repo| repo.change(&entry.path));
        let searching = self.search.is_some();
        let origin = entry.origin.as_ref().and_then(|origin| origin.parent());
        let wide = searching || origin.is_some();
        let place = if let Some(origin) = origin {
            origin.to_string_lossy().into_owned()
        } else if searching {
            let root = self.folder().unwrap_or(Path::new(""));
            let parent = entry.path.parent().unwrap_or(root);
            parent.strip_prefix(root).unwrap_or(parent).to_string_lossy().into_owned()
        } else {
            match entry.extension() {
                "" => entry.kind.label().to_string(),
                ext => ext.to_uppercase(),
            }
        };
        let picture = self.picture(&entry, px(20.), cx);
        let unfolds = full && self.unfolds();
        let below = self.folder().filter(|_| unfolds).and_then(|dir| entry.path.strip_prefix(dir).ok());
        let depth = below.map_or(0, |below| below.components().count().saturating_sub(1));
        let fold = entry.is_dir().then(|| {
            let open = self.unfolded.contains(&entry.path);
            Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(14.))
        });
        let row = self
            .item(at, &entry, cx)
            .size_full()
            .rounded(px(8.))
            .px_3()
            .gap_3()
            .flex()
            .items_center()
            .when(self.cursor == Some(at), |row| {
                // La position est un point du fil.
                row.child(div().absolute().left(px(2.)).top(px(13.)).size(px(6.)).rounded_full().bg(p.fil))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .gap(px(9.))
                    .flex()
                    .items_center()
                    .when(unfolds, |name| {
                        name.pl(px(20. * depth as f32))
                            .child(div().w(px(14.)).flex_none().text_color(p.ink3).children(fold))
                    })
                    .child(self.grip("icone", &entry.path, div().flex_none().child(picture), cx))
                    .child(self.name(&entry, cx))
                    .when(entry.link, |name| name.child(mark(IconName::Link, "Lien", p.ink3)))
                    .when(entry.cloud, |name| name.child(mark(IconName::Cloud, "En ligne seulement", p.ink3)))
                    .when_some(change.filter(|c| *c > Change::Ignored), |name, change| {
                        let (letter, hint) = match change {
                            Change::Conflict => ("C", "Git : conflit"),
                            Change::New => ("N", "Git : nouveau"),
                            _ => ("M", "Git : modifié"),
                        };
                        let color = kind_color(if change == Change::New { Kind::Code } else { Kind::Image }, cx);
                        name.child(
                            div()
                                .id("git")
                                .flex_none()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(if change == Change::Conflict { p.danger } else { color })
                                .child(letter)
                                .tooltip(move |window, cx| component::tooltip::Tooltip::new(hint).build(window, cx)),
                        )
                    }),
            )
            .when(full, |row| {
                let date = entry.date().map(human_date).unwrap_or_default();
                let (has_date, has_kind) = self.roomy();
                row.when(has_date, |row| row.child(div().w(px(140.)).flex_none().text_color(p.ink2).child(date)))
                    .when(has_kind, |row| {
                        row.child(
                            div()
                                .w(px(if wide { 220. } else { 90. }))
                                .flex_none()
                                .truncate()
                                .text_color(p.ink2)
                                .child(place),
                        )
                    })
                    .child(
                        // La barre compare au plus gros élément du dossier.
                        div()
                            .relative()
                            .w(px(110.))
                            .h(px(20.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(
                                div()
                                    .absolute()
                                    .right_0()
                                    .bottom_0()
                                    .h(px(2.))
                                    .rounded(px(1.))
                                    .w(relative(share))
                                    .bg(kind_color(entry.kind, cx).opacity(0.5)),
                            )
                            .child(div().text_color(p.ink2).child(match size {
                                Some(size) => human_size(size),
                                None if self.measuring => "…".into(),
                                None => String::new(),
                            })),
                    )
            });
        Some(inset(row))
    }

    // ---- Grille ----

    fn grid(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.columns = (((self.map_area.w - 24.) / TILE_WIDTH) as usize).max(1);
        let columns = self.columns;
        let list = self.rows(
            "grille",
            self.shown.len().div_ceil(columns),
            &self.scroll.clone(),
            cx,
            move |this, range, cx| {
                range
                    .map(|line| {
                        let tiles: Vec<_> =
                            (line * columns..(line + 1) * columns).filter_map(|at| this.tile(at, cx)).collect();
                        div().h(TILE_HEIGHT).px_3().flex().children(tiles).into_any_element()
                    })
                    .collect()
            },
        );
        div().size_full().pt_2().flex().flex_col().child(list).into_any_element()
    }

    fn tile(&mut self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.at(at)?.clone();
        let p = palette(cx);
        let renaming = self.renaming.as_ref().is_some_and(|(path, ..)| *path == entry.path);
        let label = if renaming {
            self.name(&entry, cx)
        } else {
            let label = div().max_w_full().text_center().line_clamp(2).line_height(px(16.)).child(entry.name.clone());
            self.grip("nom", &entry.path, label, cx).into_any_element()
        };
        let picture = div().size(px(84.)).flex_none().flex().items_center().justify_center();
        let picture = picture.child(self.picture(&entry, px(84.), cx));
        Some(
            self.item(at, &entry, cx)
                .w(px(TILE_WIDTH))
                .h(TILE_HEIGHT - px(TILE_GAP))
                .flex_none()
                .p_2()
                .gap_2()
                .rounded(px(12.))
                .flex()
                .flex_col()
                .items_center()
                .text_size(px(12.))
                .when(self.cursor == Some(at), |tile| {
                    tile.child(div().absolute().left(px(6.)).top(px(6.)).size(px(8.)).rounded_full().bg(p.fil))
                })
                .child(self.grip("icone", &entry.path, picture, cx))
                .child(label)
                .into_any_element(),
        )
    }

    // ---- Colonnes ----

    fn columns_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let here = self.folder().map(Path::to_path_buf).unwrap_or_default();
        let parents =
            self.rows("parents", self.parent.len(), &self.parent_scroll.clone(), cx, move |this, range, cx| {
                let p = palette(cx);
                range
                    .filter_map(|i| this.parent.get(i).cloned())
                    .map(|entry| {
                        let current = entry.path == here;
                        let to = entry.path.clone();
                        inset(side_row(&entry, current, p, cx).on_click(
                            cx.listener(move |this, _, window, cx| this.go(Place::Folder(to.clone()), window, cx)),
                        ))
                    })
                    .collect()
            });
        let below = match (&self.child, self.cursor.and_then(|c| self.at(c)).cloned()) {
            (Some((path, entries)), Some(entry)) if *path == entry.path => {
                let folder = path.clone();
                let more = entries.len().saturating_sub(200);
                div()
                    .id("dessous")
                    .size_full()
                    .overflow_y_scroll()
                    .pt_1()
                    .children(entries.iter().take(200).map(|entry| {
                        let (folder, path) = (folder.clone(), entry.path.clone());
                        inset(side_row(entry, false, p, cx).on_click(cx.listener(move |this, _, window, cx| {
                            this.reveal(vec![path.clone()]);
                            this.go(Place::Folder(folder.clone()), window, cx);
                        })))
                    }))
                    .when(more > 0, |list| {
                        list.child(div().px_3().py_2().text_color(p.ink3).child(format!("et {more} de plus")))
                    })
                    .when(entries.is_empty(), |list| list.child(div().p_3().text_color(p.ink3).child("Dossier vide")))
                    .into_any_element()
            }
            (_, Some(entry)) if !entry.is_dir() => div()
                .size_full()
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .child(self.picture(&entry, px(220.), cx))
                .into_any_element(),
            _ => div().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .w(relative(0.25))
                    .h_full()
                    .flex()
                    .flex_col()
                    .pt_1()
                    .border_r_1()
                    .border_color(p.line)
                    .child(parents),
            )
            .child(div().w(relative(0.42)).h_full().flex().flex_col().pt_1().border_r_1().border_color(p.line).child(
                self.rows("ici", self.shown.len(), &self.scroll.clone(), cx, |this, range, cx| {
                    range.filter_map(|at| this.row(at, false, cx)).collect()
                }),
            ))
            .child(div().flex_1().min_w_0().h_full().child(below))
            .into_any_element()
    }

    // ---- Accueil ----

    fn home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let title = move |text: &'static str| {
            div().pb_3().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink).child(text)
        };
        let places = cx.global::<Lieux>();
        let (drives, folders) = (places.drives.clone(), places.folders.clone());
        let recent: Vec<PathBuf> = places
            .visits
            .best(ariane_core::ops::now())
            .into_iter()
            .filter(|path| path.parent().is_some() && !folders.iter().any(|(_, known)| known == path))
            .take(8)
            .map(Path::to_path_buf)
            .collect();
        fn open(path: PathBuf, cx: &mut Context<Browser>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
            cx.listener(move |this, _, window, cx| this.go(Place::Folder(path.clone()), window, cx))
        }
        let disks = drives.iter().enumerate().map(|(i, drive)| {
            let used = drive.total.saturating_sub(drive.free);
            let share = used as f32 / drive.total.max(1) as f32;
            div()
                .id(("disque", i))
                .w(px(330.))
                .p_4()
                .gap_4()
                .flex()
                .items_center()
                .rounded(px(14.))
                .bg(p.surface)
                .hover(|style| style.bg(p.hover))
                .drop_into(drive.path.clone(), cx)
                .on_click(open(drive.path.clone(), cx))
                .child(icones::draw(icones::DRIVE, 48., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(format!(
                            "{} ({})",
                            drive.label,
                            folder_name(&drive.path)
                        )))
                        .child(gauge(share, 8., cx))
                        .child(div().text_color(p.ink2).text_size(px(12.)).child(format!(
                            "{} libres sur {}",
                            human_size(drive.free),
                            human_size(drive.total)
                        ))),
                )
        });
        let disks: Vec<_> = disks.collect();
        let known = folders.iter().enumerate().map(|(i, (name, path))| {
            let (icon, color) = known_icon(name, cx);
            div()
                .id(("connu", i))
                .w(px(212.))
                .h(px(60.))
                .px_3()
                .gap_3()
                .flex()
                .items_center()
                .rounded(px(14.))
                .bg(p.surface)
                .hover(|style| style.bg(p.hover))
                .drop_into(path.clone(), cx)
                .on_click(open(path.clone(), cx))
                .child(
                    div()
                        .size(px(36.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .bg(color.opacity(0.18))
                        .child(Icon::new(icon).size(px(19.)).text_color(color)),
                )
                .child(*name)
        });
        let known: Vec<_> = known.collect();
        let last = recent.len().saturating_sub(1);
        let thread = recent.iter().enumerate().map(|(i, path)| {
            let parent = path.parent().map(|parent| parent.to_string_lossy().into_owned()).unwrap_or_default();
            div()
                .id(("reprise", i))
                .h(px(46.))
                .max_w(px(620.))
                .pr_3()
                .flex()
                .items_center()
                .rounded(px(10.))
                .hover(|style| style.bg(p.hover))
                .on_click(open(path.clone(), cx))
                .child(knot(i == 0, i == last, i == 0, p))
                .child(
                    div()
                        .min_w_0()
                        .child(div().truncate().child(folder_name(path)))
                        .child(div().truncate().text_size(px(12.)).text_color(p.ink3).child(parent)),
                )
        });
        div()
            .id("accueil")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_6()
            .child(div().child(title("Disques")).child(div().flex().flex_wrap().gap_3().children(disks)))
            .child(div().child(title("Dossiers")).child(div().flex().flex_wrap().gap_3().children(known)))
            .when(!recent.is_empty(), |home| {
                home.child(
                    div()
                        .child(title("Reprendre le fil"))
                        .child(div().ml(px(-8.)).children(thread.collect::<Vec<_>>())),
                )
            })
            .into_any_element()
    }

    // ---- Vide, erreurs, bas de page ----

    pub fn empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let filtered = !self.filter.read(cx).value().is_empty();
        let bin = self.place == Place::Bin;
        let text = if bin && filtered {
            "Rien ne correspond dans la corbeille."
        } else if bin {
            "La corbeille est vide."
        } else if self.search.is_some() {
            "Rien trouvé ici ni dans les sous-dossiers. Échap revient au dossier."
        } else if filtered {
            "Rien ne correspond dans ce dossier. Entrée cherche aussi dans les sous-dossiers."
        } else if !self.entries.is_empty() {
            "Tout est caché ici. Ctrl+H affiche les éléments cachés."
        } else {
            "Dossier vide. Dépose des fichiers ici, ou Ctrl+Maj+N pour créer un dossier."
        };
        let icon = if bin { IconName::Trash } else { IconName::FolderOpen };
        self.message(if filtered { IconName::SearchX } else { icon }, text.into(), cx)
    }

    /// Bandeau de la corbeille : rendre ce qui est choisi, ou tout effacer.
    fn bin_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .px_5()
            .pb_3()
            .gap_3()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(palette(cx).ink2)
                    .child("Tout peut revenir à sa place tant que la corbeille n’est pas vidée."),
            )
            .child(
                Button::new("restaurer")
                    .label("Restaurer")
                    .small()
                    .primary()
                    .disabled(self.chosen().is_empty())
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(Restore), cx)),
            )
            .child(
                Button::new("vider")
                    .label("Vider la corbeille…")
                    .small()
                    .outline()
                    .disabled(self.entries.is_empty())
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(EmptyBin), cx)),
            )
    }

    fn message(&self, icon: IconName, text: String, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .text_color(p.ink2)
            .child(Icon::new(icon).size(px(34.)).text_color(p.ink3))
            .child(div().max_w(px(380.)).text_center().child(text))
            .into_any_element()
    }

    fn status(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let chosen = self.chosen();
        let sizes = &cx.global::<SizeCache>().0;
        // Un dossier pas encore mesuré rendrait le total faux : rien plutôt qu'un chiffre trop petit.
        let bytes: Option<u64> =
            chosen.iter().map(|e| if e.is_dir() { sizes.get(&e.path).copied() } else { Some(e.size) }).sum();
        let picked = chosen.len();
        let text = match &self.search {
            Some(search) if search.running => {
                let found = count(self.shown.len(), "résultat", "résultats");
                format!("{found}, {} éléments examinés…", self.search_seen())
            }
            Some(search) if search.capped => format!("{} premiers résultats, précise la recherche", self.shown.len()),
            Some(_) => count(self.shown.len(), "résultat", "résultats"),
            None if self.in_space() && Settings::get(cx).shows_planets() => {
                "Double-clic : entrer dans un dossier. Clic sur le soleil : remonter.".into()
            }
            None if self.in_space() => "Double-clic : agrandir un dossier".into(),
            None => count(self.shown.len(), "élément", "éléments"),
        };
        div()
            .h(px(38.))
            .flex_none()
            .w_full()
            .pl_5()
            .pr_3()
            .gap_4()
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(p.ink2)
            .child(div().min_w_0().truncate().child(text))
            .when(self.map_scanning, |bar| bar.child(Spinner::new().xsmall().color(p.ink3)))
            .when(picked > 0, |bar| {
                let size = bytes.map(|bytes| format!(", {}", human_size(bytes))).unwrap_or_default();
                let chosen = count(picked, "sélectionné", "sélectionnés");
                bar.child(div().text_color(p.ink).child(format!("{chosen}{size}")))
            })
            .when_some(self.repo.as_ref(), |bar, repo| {
                let mut label = repo.branch.clone();
                if repo.ahead > 0 {
                    label += &format!(" ↑{}", repo.ahead);
                }
                if repo.behind > 0 {
                    label += &format!(" ↓{}", repo.behind);
                }
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Icon::new(IconName::GitBranch).size(px(13.)))
                        .child(label)
                        .when(repo.changed(), |branch| {
                            branch.child(div().size(px(6.)).rounded_full().bg(kind_color(Kind::Image, cx)))
                        }),
                )
            })
    }
}

/// Un nœud du fil dessiné à la verticale. `full` : plein.
pub fn knot(first: bool, last: bool, full: bool, p: theme::Palette) -> Div {
    let half = |visible: bool| div().w(px(2.)).flex_1().when(visible, |line| line.bg(p.fil));
    div()
        .w(px(28.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .child(half(!first))
        .child(
            div()
                .size(px(10.))
                .flex_none()
                .rounded_full()
                .border_2()
                .border_color(p.fil)
                .when(full, |dot| dot.bg(p.fil)),
        )
        .child(half(!last))
}

fn mark(icon: IconName, hint: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .id(hint)
        .flex_none()
        .child(Icon::new(icon).size(px(13.)).text_color(color))
        .tooltip(move |window, cx| component::tooltip::Tooltip::new(hint).build(window, cx))
}

/// Une ligne aux bords ronds, écartée des bords de sa colonne.
fn inset(row: Stateful<Div>) -> AnyElement {
    div().h(ROW).w_full().px_2().py(px(1.)).child(row).into_any_element()
}

/// Ligne courte des colonnes voisines.
fn side_row(entry: &Entry, current: bool, p: theme::Palette, cx: &App) -> Stateful<Div> {
    div()
        .id(ElementId::Name(entry.path.to_string_lossy().into_owned().into()))
        .size_full()
        .rounded(px(8.))
        .px_3()
        .gap_2()
        .flex()
        .items_center()
        .text_color(if current { p.ink } else { p.ink2 })
        .when(current, |row| row.bg(p.select))
        .when(!current, |row| row.hover(|style| style.bg(p.hover)))
        .child(icones::file(entry.kind, &entry.name, 19., cx))
        .child(div().flex_1().min_w_0().truncate().child(entry.name.clone()))
}
