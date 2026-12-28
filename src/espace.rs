//! La vue Espace, à la manière de WinDirStat : l'arborescence et les types de fichiers en haut, une vue
//! d'ensemble sur toute la largeur en bas, en planètes ou en carte. Choisir un élément d'un côté le montre
//! des deux. Le décor est un ciel de nuit, ou le fond d'Ariane (`Settings::sky`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use ariane_core::entree::{Kind, human_date, human_size};
use ariane_core::tailles::{Node, Survey};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::arbre::{Column, Tree};
use crate::browser::{Browser, Place, folder_name, open_file};
use crate::carte::{self, Chart, Spot};
use crate::icones;
use crate::reglages::{Settings, View};
use crate::theme::{gauge, kind_color, kind_tint, palette};
use crate::views::{Dragged, DropTarget as _, count, grouped, segment, segments};
use crate::*;

pub const LINE: Pixels = px(28.);
/// En dessous, les types de fichiers n'ont plus la place d'être à côté de l'arborescence.
const WIDE: f32 = 760.;
const CRUMBS: Pixels = px(38.);
const TYPES: f32 = 400.;

/// Barres de l'arborescence : une couleur par niveau, pour suivre l'emboîtement des yeux.
const LEVELS: [Kind; 5] = [Kind::Document, Kind::Code, Kind::Image, Kind::Archive, Kind::Audio];

pub struct Map {
    pub survey: Survey,
    /// Temps de la mesure : au-delà de quelques secondes, on ne la refait pas sans qu'on le demande.
    pub took: Duration,
    pub tree: Tree,
    pub chart: Chart,
    /// À gauche, les plus gros fichiers au lieu de l'arborescence.
    biggest: bool,
    scrolls: [UniformListScrollHandle; 2],
}

impl Map {
    pub fn new(survey: Survey, took: Duration, planets: bool) -> Map {
        let (tree, chart) = (Tree::new(&survey.root), Chart::new(&survey.types, planets));
        Map { survey, took, tree, chart, biggest: false, scrolls: Default::default() }
    }

    pub fn shown_tree(&self) -> Option<&Tree> {
        (!self.biggest).then_some(&self.tree)
    }

    /// Une nouvelle mesure du même dossier : les plis, le tri et le zoom restent.
    pub fn renew(&mut self, survey: Survey, took: Duration) {
        self.chart.renew(&survey.types);
        (self.survey, self.took) = (survey, took);
        self.tree.unfold(&self.survey.root);
    }

    /// Des éléments ont quitté le disque : la carte suit sans tout mesurer à nouveau.
    pub fn forget(&mut self, paths: &[PathBuf]) {
        // Un élément qui a refusé de partir est toujours là.
        let gone = paths.iter().filter(|path| path.symlink_metadata().is_err());
        if gone.filter(|path| self.survey.forget(path)).count() > 0 {
            self.chart.redo();
            self.tree.unfold(&self.survey.root);
        }
    }
}

pub fn percent(share: f32) -> String {
    format!("{:.1} %", 100. * share).replace('.', ",")
}

impl Browser {
    /// Passe des planètes à la carte, ou l'inverse.
    pub fn show_planets(&mut self, planets: bool) {
        if let Some(map) = self.map.as_mut().filter(|map| map.chart.planets != planets) {
            map.chart.planets = planets;
            map.chart.redo();
        }
    }

    /// La vue Espace est à l'écran : ni filtre ni recherche, qui montrent une liste.
    pub fn in_space(&self) -> bool {
        self.view == View::Map && self.search.is_none() && !self.filtering() && self.folder().is_some()
    }

    /// Ouvre l'analyse du dossier affiché, ou du disque de Windows depuis l'accueil.
    pub fn show_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder().is_none() {
            let Some(drive) = cx.global::<Lieux>().drives.first().map(|drive| drive.path.clone()) else { return };
            self.go(Place::Folder(drive), window, cx);
        }
        self.set_view(View::Map, cx);
    }

    /// Bandeau d'un disque : ce qu'il contient, ce qui reste, et de quoi faire de la place.
    pub fn drive_header(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let here = self.folder()?;
        let drive = cx.global::<Lieux>().drives.iter().find(|drive| drive.path == here)?.clone();
        let total = drive.total.max(1) as f32;
        let used = drive.total.saturating_sub(drive.free);
        // Après une analyse, la barre montre la part de chaque nature de fichiers.
        let mut kinds: Vec<(Kind, u64)> = Vec::new();
        for one in self.map.iter().flat_map(|map| &map.survey.types) {
            match kinds.iter_mut().find(|(kind, _)| *kind == one.kind) {
                Some((_, size)) => *size += one.size,
                None => kinds.push((one.kind, one.size)),
            }
        }
        kinds.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
        let bar = if kinds.is_empty() {
            gauge(used as f32 / total, 10., cx)
        } else {
            let parts = kinds.iter().map(|(kind, size)| {
                div().h_full().w(relative(*size as f32 / total)).bg(kind_color(*kind, cx)).into_any_element()
            });
            div()
                .h(px(10.))
                .w_full()
                .flex()
                .rounded(px(5.))
                .overflow_hidden()
                .bg(p.line)
                .children(parts.collect::<Vec<_>>())
        };
        let legend = kinds.iter().take(6).map(|(kind, size)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(8.)).rounded_full().bg(kind_color(*kind, cx)))
                .child(kind.label())
                .child(div().text_color(p.ink3).child(human_size(*size)))
        });
        let legend: Vec<_> = legend.collect();
        Some(
            div()
                .flex_none()
                .mx_3()
                .mb_2()
                .p_4()
                .rounded(px(14.))
                .bg(p.surface)
                .flex()
                .gap_4()
                .items_center()
                .child(icones::draw(icones::DRIVE, 56., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(16.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(format!("{} ({})", drive.label, folder_name(&drive.path))),
                                        )
                                        .child(div().truncate().text_color(p.ink2).child(format!(
                                            "{} libres sur {}",
                                            human_size(drive.free),
                                            human_size(drive.total)
                                        ))),
                                )
                                .child(
                                    Button::new("analyser")
                                        .primary()
                                        .small()
                                        .icon(Icon::new(IconName::ChartPie))
                                        .label("Analyser l’espace")
                                        .on_click(cx.listener(|this, _, window, cx| this.show_space(window, cx))),
                                )
                                .child(
                                    Button::new("menage-disque")
                                        .small()
                                        .outline()
                                        .icon(Icon::new(IconName::Sparkles))
                                        .label("Faire le ménage")
                                        .on_click(|_, window, cx| window.dispatch_action(Box::new(Clean), cx)),
                                ),
                        )
                        .child(bar)
                        .when(!legend.is_empty(), |body| {
                            body.child(div().flex().flex_wrap().gap_x_4().gap_y_1().text_size(px(12.)).children(legend))
                        }),
                )
                .into_any_element(),
        )
    }

    pub fn space_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::space(cx);
        let Some(map) = &self.map else {
            let seen = self.map_seen.load(Relaxed) as usize;
            let waiting = div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(p.ink2)
                .child(Spinner::new().color(p.accent))
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child(format!("Exploration de {}", self.place.title())),
                )
                .child(format!("{} mesurés", count(seen, "fichier", "fichiers")));
            return sky(waiting, p, cx);
        };
        if map.survey.root.children.is_empty() {
            return self.empty(cx);
        }
        let left = if map.biggest { self.biggest_files(cx) } else { self.tree(cx) };
        let top = if self.map_area.w > WIDE {
            h_resizable("haut")
                .child(resizable_panel().child(left))
                .child(resizable_panel().size(px(TYPES)).size_range(px(220.)..px(600.)).child(self.types(cx)))
                .into_any_element()
        } else {
            left
        };
        let tables = div().size_full().rounded(px(11.)).overflow_hidden();
        let tables = tables.bg(p.surface).border_1().border_color(p.line).child(top);
        let tables = div().size_full().px_2().pb_1().child(tables);
        let parts = if Settings::get(cx).overview {
            let overview = div().relative().size_full().child(self.space_map(cx)).children(self.crumbs(cx));
            v_resizable("espace")
                .child(resizable_panel().size(px(self.map_area.h * 0.42)).child(tables))
                .child(resizable_panel().child(overview))
                .into_any_element()
        } else {
            tables.into_any_element()
        };
        let view = div()
            .size_full()
            .flex()
            .flex_col()
            // Un clic à côté des lignes ne vide pas la sélection.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if !std::mem::replace(&mut this.hit, true) {
                        this.start_lasso(event, cx);
                    }
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, _| this.hit = true))
            .children(self.space_bar(cx))
            .child(div().flex_1().min_h_0().w_full().child(parts));
        sky(view, p, cx)
    }

    /// Le dossier de la vue d'ensemble, ceux qui y mènent, et le choix entre planètes et carte.
    fn crumbs(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = theme::space(cx);
        let map = self.map.as_ref()?;
        let root = &map.survey.root.path;
        let here = &map.chart.shown(&map.survey.root).path;
        let mut steps: Vec<&Path> = here.ancestors().take_while(|step| step.starts_with(root)).collect();
        steps.truncate(4);
        steps.reverse();
        let planets = map.chart.planets;
        if planets && steps.len() == 1 {
            // Le soleil porte déjà ce nom.
            steps.clear();
        }
        let last = steps.len().saturating_sub(1);
        let steps = steps.into_iter().enumerate().map(|(i, step)| {
            let to = step.to_path_buf();
            let name = div()
                .id(("etape", i))
                .min_w_0()
                .truncate()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(6.))
                .child(folder_name(step))
                .when(i == last, |crumb| crumb.font_weight(FontWeight::SEMIBOLD))
                .when(i < last, |crumb| {
                    crumb
                        .text_color(p.ink2)
                        .hover(|style| style.bg(p.hover).text_color(p.ink))
                        .on_click(cx.listener(move |this, _, _, cx| this.zoom_to(to.clone(), cx)))
                });
            let arrow = Icon::new(IconName::ChevronRight).size(px(13.)).text_color(p.ink3);
            div().min_w_0().flex().items_center().gap_1().when(i > 0, |crumb| crumb.child(arrow)).child(name)
        });
        let steps: Vec<_> = steps.collect();
        let choice = |id: &'static str, icon: IconName, planets: bool, cx: &mut Context<Self>| {
            segment(id, icon, Some(id), map.chart.planets == planets, p).on_click(cx.listener(move |this, _, _, cx| {
                this.show_planets(planets);
                Settings::change(cx, |settings| settings.planets = planets);
                cx.notify();
            }))
        };
        let choices = segments(p).bg(p.raised).child(choice("Planètes", IconName::Orbit, true, cx)).child(choice(
            "Carte",
            IconName::LayoutDashboard,
            false,
            cx,
        ));
        let hide = segments(p).bg(p.raised).child(
            segment("Masquer", IconName::PanelBottomClose, Some("Masquer"), false, p).on_click(cx.listener(
                |_, _, _, cx| {
                    Settings::change(cx, |settings| settings.overview = false);
                    cx.notify();
                },
            )),
        );
        Some(
            div()
                .absolute()
                .top_0()
                .occlude()
                .h(CRUMBS)
                .w_full()
                .pl(px(if planets { 140. } else { 12. }))
                .pr_3()
                .gap_3()
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().flex().items_center().children(steps))
                .when(!Settings::get(cx).performance, |bar| bar.child(choices))
                .child(hide),
        )
    }

    /// Ce qui est mesuré, et quoi en faire.
    fn space_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = theme::space(cx);
        let map = self.map.as_ref()?;
        let root = &map.survey.root;
        let drive = cx.global::<Lieux>().drives.iter().find(|drive| drive.path == root.path);
        let mut text = format!("{} dans {}", human_size(root.size), count(root.files as usize, "fichier", "fichiers"));
        if let Some(drive) = drive {
            text += &format!(", {} libres sur {}", human_size(drive.free), human_size(drive.total));
            // Ce que Windows compte et qu'on ne voit pas : dossiers refusés, points de restauration.
            let unseen = (drive.total - drive.free.min(drive.total)).saturating_sub(root.size);
            if unseen > 1 << 30 {
                text += &format!(", {} réservés à Windows", human_size(unseen));
            }
        }
        let tab = |id: &'static str, icon: IconName, biggest: bool, cx: &mut Context<Self>| {
            segment(id, icon, Some(id), map.biggest == biggest, p).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(map) = &mut this.map {
                    map.biggest = biggest;
                    cx.notify();
                }
            }))
        };
        Some(
            div()
                .h(px(40.))
                .flex_none()
                .w_full()
                .px_3()
                .gap_3()
                .flex()
                .items_center()
                .child(segments(p).child(tab("Dossiers", IconName::FolderTree, false, cx)).child(tab(
                    "Plus gros fichiers",
                    IconName::ArrowDownWideNarrow,
                    true,
                    cx,
                )))
                .child(div().flex_1().min_w_0().truncate().text_color(p.ink2).child(text))
                .when(self.map_scanning, |bar| bar.child(Spinner::new().xsmall().color(p.accent)))
                .when(!Settings::get(cx).overview, |bar| {
                    let show = segment("Vue du disque", IconName::PanelBottomOpen, Some("Vue du disque"), false, p);
                    bar.child(segments(p).child(show.on_click(cx.listener(|_, _, _, cx| {
                        Settings::change(cx, |settings| settings.overview = true);
                        cx.notify();
                    }))))
                })
                .child(
                    segments(p).child(
                        segment("Mesurer à nouveau", IconName::RefreshCw, None, false, p)
                            .tooltip(|window, cx| {
                                component::tooltip::Tooltip::new("Mesurer à nouveau").build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.scan_map(cx))),
                    ),
                )
                .child(
                    segments(p).child(
                        segment("Faire le ménage", IconName::Sparkles, Some("Faire le ménage"), false, p)
                            .text_color(p.ink)
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Clean), cx)),
                    ),
                ),
        )
    }

    // ---- L'arborescence ----

    /// Les colonnes qui tiennent à côté du nom : fichiers, dossiers, date.
    fn tree_columns(&self) -> [bool; 3] {
        let room = self.map_area.w - if self.map_area.w > WIDE { TYPES } else { 0. };
        [room > 480., room > 760., room > 590.]
    }

    fn tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::space(cx);
        let Some(map) = &self.map else { return div().into_any_element() };
        let [files, folders, date] = self.tree_columns();
        let (column, descending) = (map.tree.column, map.tree.descending);
        let head = |id: Column, label: &'static str, cx: &mut Context<Self>| {
            let on = column == id;
            let arrow = if descending { IconName::ChevronDown } else { IconName::ChevronUp };
            div()
                .id(label)
                .flex()
                .items_center()
                .gap_1()
                .text_color(if on { p.ink } else { p.ink3 })
                .hover(|style| style.text_color(p.ink))
                .child(label)
                .when(on, |head| head.child(Icon::new(arrow).size(px(11.))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(map) = &mut this.map {
                        map.tree.sort_by(id, &map.survey.root);
                        cx.notify();
                    }
                }))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                header(p)
                    .child(head(Column::Name, "Nom", cx).flex_1().pl(px(24.)))
                    .child(div().w(px(132.)).flex_none().text_color(p.ink3).child("Part du dossier"))
                    .child(head(Column::Size, "Taille", cx).w(px(72.)).flex_none().justify_end())
                    .when(files, |row| {
                        row.child(head(Column::Files, "Fichiers", cx).w(px(64.)).flex_none().justify_end())
                    })
                    .when(folders, |row| {
                        row.child(head(Column::Folders, "Dossiers", cx).w(px(64.)).flex_none().justify_end())
                    })
                    .when(date, |row| {
                        row.child(head(Column::Modified, "Modifié", cx).w(px(116.)).flex_none().justify_end())
                    }),
            )
            .child(self.rows("arbre", map.tree.branches.len(), &map.tree.scroll, cx, |this, range, cx| {
                range.filter_map(|at| this.branch(at, cx)).collect()
            }))
            .into_any_element()
    }

    fn branch(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = theme::space(cx);
        let map = self.map.as_ref()?;
        let branch = map.tree.branches.get(at)?.clone();
        let selected = !branch.crumbs && self.selected.contains(&branch.path);
        let [files, folders, date] = self.tree_columns();
        let path = branch.path.clone();
        let toggle = {
            let path = path.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_branch(&path, cx))
        };
        let icon = if at == 0 && path.parent().is_none() {
            icones::draw(icones::DRIVE, 18., cx)
        } else {
            icones::file(if branch.crumbs { Kind::Other } else { branch.kind }, &branch.name, 18., cx)
        };
        let number =
            |width: f32, text: String| div().w(px(width)).flex_none().text_right().text_color(p.ink2).child(text);
        let color = kind_tint(LEVELS[branch.depth % LEVELS.len()], p.dark);
        let label = div().min_w_0().gap(px(6.)).flex().items_center().child(icon).child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .when(branch.crumbs, |name| name.text_color(p.ink3))
                .child(branch.name.clone()),
        );
        let row = div()
            .id(("branche", at))
            .relative()
            .size_full()
            .rounded(px(7.))
            .px_2()
            .gap_2()
            .flex()
            .items_center()
            .when(selected, |row| row.bg(p.select))
            .when(!selected, |row| row.hover(|style| style.bg(p.hover)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(16. * branch.depth as f32))
                    .gap(px(6.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id(("pli", at))
                            .size(px(18.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .text_color(p.ink3)
                            .when_some(branch.open, |fold, open| {
                                let icon = if open { IconName::ChevronDown } else { IconName::ChevronRight };
                                fold.hover(|style| style.bg(p.hover).text_color(p.ink))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(toggle)
                                    .child(Icon::new(icon).size(px(14.)))
                            }),
                    )
                    .child(if branch.crumbs {
                        label.into_any_element()
                    } else {
                        self.grip("prise", &path, label, cx).into_any_element()
                    }),
            )
            .child(
                div()
                    .w(px(132.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().h(px(8.)).rounded(px(4.)).bg(p.line).child(
                        div().h_full().rounded(px(4.)).w(relative(branch.share.clamp(0.02, 1.))).bg(linear_gradient(
                            90.,
                            linear_color_stop(color.opacity(0.7), 0.),
                            linear_color_stop(color, 1.),
                        )),
                    ))
                    .child(number(48., percent(branch.share))),
            )
            .child(number(72., human_size(branch.size)).text_color(p.ink))
            .when(files, |row| {
                row.child(number(
                    64.,
                    if branch.kind == Kind::Folder { grouped(branch.files as usize) } else { String::new() },
                ))
            })
            .when(folders, |row| {
                let some = branch.kind == Kind::Folder && branch.folders > 0;
                row.child(number(64., if some { grouped(branch.folders as usize) } else { String::new() }))
            })
            .when(date, |row| row.child(number(116., branch.newest.map(human_date).unwrap_or_default())));
        let line = div().h(LINE).w_full().px_2();
        if branch.crumbs {
            return Some(line.child(row).into_any_element());
        }
        let folder = branch.kind == Kind::Folder;
        let (left, right, single, double) = (path.clone(), path.clone(), path.clone(), path.clone());
        let row = row
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let known = this.selected.contains(&left);
                    let held = std::mem::replace(&mut this.hit, true) || known;
                    // Une ligne déjà choisie le reste : elle va peut-être partir avec les autres.
                    if event.modifiers.control || !known {
                        this.pick(&left, event.modifiers.control, cx);
                    }
                    if !held {
                        this.start_lasso(event, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    if !this.selected.contains(&right) {
                        this.pick(&right, false, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if this.swept {
                    return;
                }
                if event.click_count() == 2 && folder {
                    this.toggle_branch(&double, cx);
                } else if event.click_count() == 2 {
                    open_file(double.clone(), cx);
                } else if !event.modifiers().control && this.selected.len() > 1 {
                    this.pick(&single, false, cx);
                }
            }))
            .when(selected && self.lasso.is_none(), |row| {
                row.on_drag(Dragged::row(cx.weak_entity(), path.clone()), |dragged, _, _, cx| dragged.start(cx))
            })
            .when(folder, |row| row.drop_into(path, cx));
        Some(line.child(row).into_any_element())
    }

    pub fn toggle_branch(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(map) = &mut self.map {
            map.tree.toggle(path, &map.survey.root);
            cx.notify();
        }
    }

    /// Flèches haut et bas dans l'arborescence.
    pub fn step_in_tree(&mut self, delta: isize, add: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.map.as_ref().and_then(|map| map.tree.step(delta)) {
            self.pick(&path, add, cx);
        }
    }

    /// Flèche droite : déplier, puis entrer. Flèche gauche : replier, puis remonter.
    pub fn fold_or_step(&mut self, unfold: bool, cx: &mut Context<Self>) {
        let Some(tree) = self.map.as_ref().map(|map| &map.tree) else { return };
        let Some(branch) = tree.position().map(|at| tree.branches[at].clone()) else { return };
        match (branch.open, unfold) {
            (Some(open), _) if open != unfold => self.toggle_branch(&branch.path, cx),
            (Some(_), true) => self.step_in_tree(1, false, cx),
            (_, false) if branch.depth > 0 => {
                if let Some(parent) = branch.path.parent() {
                    self.pick(parent, false, cx);
                }
            }
            _ => {}
        }
    }

    fn biggest_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::space(cx);
        let Some(map) = &self.map else { return div().into_any_element() };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                header(p)
                    .text_color(p.ink3)
                    .child(div().flex_1().pl(px(26.)).child("Nom"))
                    .child(div().flex_1().child("Dossier"))
                    .child(div().w(px(80.)).text_right().child("Taille")),
            )
            .child(self.rows("gros", map.survey.biggest.len(), &map.scrolls[0], cx, |this, range, cx| {
                range.filter_map(|at| this.biggest_file(at, cx)).collect()
            }))
            .into_any_element()
    }

    fn biggest_file(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = theme::space(cx);
        let Survey { root, biggest, .. } = &self.map.as_ref()?.survey;
        let Node { path, name, kind, size, .. } = biggest.get(at)?.clone();
        let parent = path.parent().unwrap_or(&root.path);
        let place = parent.strip_prefix(&root.path).unwrap_or(parent).to_string_lossy().into_owned();
        let selected = self.selected.contains(&path);
        let (left, right) = (path.clone(), path.clone());
        let row = div()
            .id(("gros", at))
            .size_full()
            .rounded(px(7.))
            .px_2()
            .gap_2()
            .flex()
            .items_center()
            .when(selected, |row| row.bg(p.select))
            .when(!selected, |row| row.hover(|style| style.bg(p.hover)))
            .child(icones::file(kind, &name, 18., cx))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(div().flex_1().min_w_0().truncate().text_color(p.ink3).child(place))
            .child(div().w(px(80.)).flex_none().text_right().child(human_size(size)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.modifiers.control || !this.selected.contains(&left) {
                        this.pick(&left, event.modifiers.control, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    if !this.selected.contains(&right) {
                        this.pick(&right, false, cx);
                    }
                }),
            )
            .on_drag(Dragged::row(cx.weak_entity(), path), |dragged, _, _, cx| dragged.start(cx));
        Some(div().h(LINE).w_full().px_2().child(row).into_any_element())
    }

    // ---- Les types de fichiers ----

    fn types(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::space(cx);
        let Some(map) = &self.map else { return div().into_any_element() };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                header(p)
                    .text_color(p.ink3)
                    .child(div().w(px(74.)).child("Type"))
                    .child(div().flex_1().child("Nature"))
                    .child(div().w(px(66.)).text_right().child("Taille"))
                    .child(div().w(px(48.)).text_right().child("Part"))
                    .child(div().w(px(56.)).text_right().child("Fichiers")),
            )
            .child(self.rows("types", map.survey.types.len(), &map.scrolls[1], cx, |this, range, cx| {
                range.filter_map(|at| this.one_type(at, cx)).collect()
            }))
            .into_any_element()
    }

    fn one_type(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = theme::space(cx);
        let map = self.map.as_ref()?;
        let one = map.survey.types.get(at)?;
        let on = map.chart.ext.as_ref() == Some(&one.ext);
        let ext = one.ext.clone();
        let color: Hsla = rgb(map.chart.color(&ext)).into();
        let share = one.size as f32 / map.survey.root.size.max(1) as f32;
        let row = div()
            .id(("type", at))
            .size_full()
            .rounded(px(7.))
            .px_2()
            .gap_2()
            .flex()
            .items_center()
            .when(on, |row| row.bg(p.select))
            .when(!on, |row| row.hover(|style| style.bg(p.hover)))
            .child(
                div()
                    .w(px(74.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(13.)).flex_none().rounded(px(4.)).bg(linear_gradient(
                        160.,
                        linear_color_stop(color, 0.),
                        linear_color_stop(color.blend(black().opacity(0.35)), 1.),
                    )))
                    .child(div().min_w_0().truncate().child(if ext.is_empty() {
                        "aucun".into()
                    } else {
                        format!(".{ext}")
                    })),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(p.ink3).child(type_name(&one.ext, one.kind)))
            .child(div().w(px(66.)).flex_none().text_right().child(human_size(one.size)))
            .child(div().w(px(48.)).flex_none().text_right().text_color(p.ink2).child(percent(share)))
            .child(div().w(px(56.)).flex_none().text_right().text_color(p.ink2).child(grouped(one.files as usize)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(map) = &mut this.map {
                    map.chart.ext = if map.chart.ext.as_ref() == Some(&ext) { None } else { Some(ext.clone()) };
                    map.chart.redo();
                    cx.notify();
                }
            }));
        Some(div().h(LINE).w_full().px_2().child(row).into_any_element())
    }

    // ---- La carte ----

    fn space_map(&self, cx: &mut Context<Self>) -> AnyElement {
        let measure = cx.entity().downgrade();
        let look = cx.entity().downgrade();
        let planets = self.map.as_ref().is_some_and(|map| map.chart.planets);
        let drawing = canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                let old = measure.update(cx, |this, cx| {
                    let map = this.map.as_mut()?;
                    let drive = cx.global::<Lieux>().drives.iter().find(|drive| drive.path == map.survey.root.path);
                    let disk = drive.map(|drive| (drive.total.saturating_sub(drive.free), drive.total));
                    if map.chart.disk != disk {
                        map.chart.disk = disk;
                        map.chart.redo();
                    }
                    Some(map.chart.prepare(&map.survey.root, bounds, scale))
                });
                for image in old.ok().flatten().into_iter().flatten() {
                    cx.drop_image(image, Some(window));
                }
            },
            move |bounds, _, window, cx| {
                let _ = look.update(cx, |this, cx| {
                    if let Some(map) = &this.map {
                        carte::paint(&map.chart, &this.selected, bounds, window, cx);
                    }
                });
            },
        );
        let view = div()
            .id("carte")
            .relative()
            .size_full()
            .child(drawing.size_full())
            .children(self.map_tip(cx))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(map) = &mut this.map {
                    map.chart.pointer = Some(event.position);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if let Some(map) = this.map.as_mut().filter(|_| !inside) {
                    map.chart.pointer = None;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| this.press(event, event.modifiers.control, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| this.press(event, false, cx)),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                let sun = this.map.as_ref().is_some_and(|map| map.chart.on_sun(event.position()));
                match event.click_count() {
                    1 if sun => this.zoom_out(cx),
                    2 if !sun => this.zoom_in(event.position(), cx),
                    _ => {}
                }
            }));
        div().size_full().when(!planets, |frame| frame.px_2().pb_2().pt(CRUMBS)).child(view).into_any_element()
    }

    fn press(&mut self, event: &MouseDownEvent, add: bool, cx: &mut Context<Self>) {
        let under = self.map.as_ref().and_then(|map| map.chart.under(event.position));
        let Some((path, crumbs)) = under.map(|spot| (spot.path.to_path_buf(), spot.crumbs)) else { return };
        if !crumbs {
            // Clic droit sur un élément choisi : le menu agit sur tous ceux qui le sont.
            if event.button == MouseButton::Left || !self.selected.contains(&path) {
                self.pick(&path, add, cx);
            }
            return;
        }
        // Un groupe n'est pas un fichier : son chemin est celui d'un autre élément, à ne jamais supprimer par erreur.
        self.selected.clear();
        self.picked.clear();
        cx.notify();
    }

    /// Entre d'un niveau, vers ce qui est sous le pointeur.
    fn zoom_in(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(map) = &self.map else { return };
        let here = map.chart.shown(&map.survey.root);
        // La ceinture rassemble plusieurs éléments : on n'entre dans aucun.
        let Some(spot) = map.chart.under(position).filter(|spot| !(spot.crumbs && map.chart.planets)) else { return };
        let next = here.children.iter().find(|child| !child.crumbs() && spot.path.starts_with(&child.path));
        if let Some(folder) = next.filter(|child| !child.children.is_empty()) {
            self.zoom_to(folder.path.clone(), cx);
        }
    }

    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        let up = self.map.as_ref().and_then(|map| map.chart.zoom.as_ref()?.parent()).map(Path::to_path_buf);
        if let Some(up) = up {
            self.zoom_to(up, cx);
        }
    }

    fn zoom_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(map) = &mut self.map else { return };
        map.chart.system.travel_from(Some(&path));
        map.chart.zoom = Some(path).filter(|path| *path != map.survey.root.path);
        map.chart.redo();
        cx.notify();
    }

    /// Étiquette qui suit le pointeur : ce que c'est, et sa part.
    fn map_tip(&self, cx: &App) -> Option<impl IntoElement> {
        let p = theme::space(cx);
        let map = self.map.as_ref()?;
        let root = &map.survey.root;
        let here = map.chart.shown(root);
        // Au plus haut, le soleil porte déjà son nom et sa taille.
        let sun = (map.chart.zoom.is_some() && map.chart.on_sun(map.chart.pointer?)).then(|| Spot {
            path: &here.path,
            name: "Remonter d’un dossier".into(),
            size: here.size,
            files: here.files,
            crumbs: false,
        });
        let spot = sun.or_else(|| map.chart.hovered())?;
        let (at, area) = map.chart.pointer_inside()?;
        let mut facts = format!(
            "{}, {} de {}",
            human_size(spot.size),
            percent(spot.size as f32 / root.size.max(1) as f32),
            folder_name(&root.path)
        );
        if spot.files > 1 {
            facts += &format!(", {}", count(spot.files as usize, "fichier", "fichiers"));
        }
        let place = spot.path.parent().filter(|_| !spot.crumbs);
        let place = place.map(|place| place.strip_prefix(&root.path).unwrap_or(place).to_string_lossy().into_owned());
        let tip = div()
            .absolute()
            .max_w(px(380.))
            .px_3()
            .py_2()
            .rounded(px(9.))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .shadow_md()
            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(spot.name))
            .child(div().text_color(p.ink2).child(facts))
            .children(
                place
                    .filter(|place| !place.is_empty())
                    .map(|place| div().truncate().text_size(px(12.)).text_color(p.ink3).child(place)),
            );
        // Du côté où il y a la place.
        let tip =
            if at.x > area.width / 2. { tip.right(area.width - at.x + px(12.)) } else { tip.left(at.x + px(16.)) };
        Some(if at.y > px(110.) { tip.bottom(area.height - at.y + px(12.)) } else { tip.top(at.y + px(18.)) })
    }
}

/// Le nom que Windows donne à ce type, demandé une seule fois.
fn type_name(ext: &str, kind: Kind) -> SharedString {
    thread_local!(static KNOWN: RefCell<HashMap<String, SharedString>> = RefCell::default());
    KNOWN.with_borrow_mut(|known| {
        if let Some(name) = known.get(ext) {
            return name.clone();
        }
        // « Fichier MP4 » n'apprend rien : la nature du fichier dit mieux.
        let named = win::type_name(ext).filter(|name| !name.to_lowercase().contains(ext));
        let name: SharedString = named.unwrap_or_else(|| kind.label().into()).into();
        known.insert(ext.into(), name.clone());
        name
    })
}

/// Pose une vue sur le ciel, dans un cadre arrondi.
fn sky(view: Div, p: theme::Palette, cx: &App) -> AnyElement {
    let settings = Settings::get(cx);
    let (night, stars_shown) = (settings.sky, settings.sky && !settings.performance);
    let stars = canvas(|_, _, _| {}, |bounds, _, window, cx| systeme::paint_sky(bounds, px(14.), window, cx));
    let frame = div().relative().size_full().rounded(px(14.)).overflow_hidden().text_color(p.ink);
    div()
        .size_full()
        .px_2()
        .child(
            frame
                .when(night, |frame| frame.bg(p.chrome))
                .when(stars_shown, |frame| frame.child(stars.absolute().size_full()))
                .child(view),
        )
        .into_any_element()
}

fn header(p: theme::Palette) -> Div {
    div()
        .h(px(28.))
        .flex_none()
        .w_full()
        .px_4()
        .gap_2()
        .flex()
        .items_center()
        .text_size(px(12.))
        .border_b_1()
        .border_color(p.line)
}
