//! Le ménage : des familles de fichiers qui peuvent partir, avec ce que ça change. Tout passe par la
//! corbeille, donc par le fil : c'est réversible tant qu'elle n'est pas vidée.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

use ariane_core::entree::{human_date, human_size};
use ariane_core::menage::{self, Family, Item, Places};
use ariane_core::{Stop, win};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::*;

use crate::theme::palette;
use crate::views::count;

const ROW: f32 = 42.;

pub enum Asked {
    Trash(Vec<PathBuf>),
    EmptyBin,
    Show(PathBuf),
}

#[derive(Clone, Copy)]
enum Row {
    Head(usize),
    One(usize, usize),
}

pub struct Cleanup {
    places: Option<Places>,
    /// `None` pendant la recherche.
    families: Option<Vec<Family>>,
    open: HashSet<usize>,
    picked: HashSet<PathBuf>,
    bin: (u64, u64),
    seen: Arc<AtomicU64>,
    stop: Stop,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<Asked> for Cleanup {}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Cleanup {
    pub fn new(places: Option<Places>, cx: &mut Context<Self>) -> Self {
        let (stop, seen) = (Stop::default(), Arc::<AtomicU64>::default());
        let (send, receive) = async_channel::bounded(1);
        std::thread::spawn({
            let (places, stop, seen) = (places.clone(), stop.clone(), seen.clone());
            move || {
                let found =
                    places.map_or(Some(Vec::new()), |places| menage::look(&places, SystemTime::now(), &stop, &seen));
                if let Some(families) = found {
                    let _ = send.send_blocking((families, win::bin_size()));
                }
            }
        });
        cx.spawn(async move |this, cx| {
            loop {
                let found = match receive.try_recv() {
                    Ok(found) => Some(found),
                    Err(async_channel::TryRecvError::Empty) => None,
                    Err(_) => return,
                };
                let over = found.is_some();
                let alive = this.update(cx, |this, cx| {
                    if let Some((families, bin)) = found {
                        let sure = families.iter().filter(|family| family.sure);
                        this.picked =
                            sure.flat_map(|family| family.items.iter().map(|item| item.path.clone())).collect();
                        (this.families, this.bin) = (Some(families), bin);
                    }
                    cx.notify();
                });
                if over || alive.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(120)).await;
            }
        })
        .detach();
        Cleanup {
            places,
            families: None,
            open: HashSet::new(),
            picked: HashSet::new(),
            bin: (0, 0),
            seen,
            stop,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn rows(&self) -> Vec<Row> {
        let families = self.families.iter().flatten().enumerate();
        families
            .flat_map(|(f, family)| {
                let shown = if self.open.contains(&f) { family.items.len() } else { 0 };
                std::iter::once(Row::Head(f)).chain((0..shown).map(move |i| Row::One(f, i)))
            })
            .collect()
    }

    fn chosen(&self) -> impl Iterator<Item = &Item> {
        self.families.iter().flatten().flat_map(|family| &family.items).filter(|item| self.picked.contains(&item.path))
    }

    /// Coche ou décoche toute une famille.
    fn toggle(&mut self, f: usize, cx: &mut Context<Self>) {
        let Some(family) = self.families.as_ref().and_then(|families| families.get(f)) else { return };
        if family.items.iter().all(|item| self.picked.contains(&item.path)) {
            family.items.iter().for_each(|item| {
                self.picked.remove(&item.path);
            });
        } else {
            self.picked.extend(family.items.iter().map(|item| item.path.clone()));
        }
        cx.notify();
    }

    /// Chemin sans ce que tout le monde sait déjà.
    fn short(&self, item: &Item) -> String {
        let bases =
            self.places.iter().flat_map(|places| [&places.temp, &places.local, &places.downloads, &places.profile]);
        let short = bases.filter_map(|base| item.path.strip_prefix(base).ok()).next();
        short.unwrap_or(&item.path).to_string_lossy().into_owned()
    }

    fn row(&self, row: Row, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let families = self.families.as_ref()?;
        let line = |id: ElementId| {
            div()
                .id(id)
                .size_full()
                .rounded(px(10.))
                .pl_3()
                .pr_4()
                .gap_3()
                .flex()
                .items_center()
                .hover(|style| style.bg(p.hover))
        };
        let row = match row {
            Row::Head(f) => {
                let family = families.get(f)?;
                let picked = family.items.iter().filter(|item| self.picked.contains(&item.path)).count();
                let arrow = if self.open.contains(&f) { IconName::ChevronDown } else { IconName::ChevronRight };
                line(("famille", f).into())
                    .child(
                        div()
                            .id(("case", f))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                Checkbox::new(("tout", f))
                                    .checked(picked == family.items.len())
                                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(f, cx))),
                            ),
                    )
                    .child(Icon::new(arrow).size(px(15.)).flex_none().text_color(p.ink3))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(family.name))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.ink3).child(family.why))
                    .child(div().flex_none().text_color(p.ink3).child(match picked {
                        0 => count(family.items.len(), "élément", "éléments"),
                        n if n == family.items.len() => count(n, "élément", "éléments"),
                        n => format!("{n} sur {}", family.items.len()),
                    }))
                    .child(div().w(px(76.)).flex_none().text_right().child(human_size(family.size())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(&f) {
                            this.open.insert(f);
                        }
                        cx.notify();
                    }))
            }
            Row::One(f, i) => {
                let item = families.get(f)?.items.get(i)?;
                let (path, show) = (item.path.clone(), item.path.clone());
                line(ElementId::NamedInteger("element".into(), (f << 32 | i) as u64))
                    .pl(px(38.))
                    .child(Checkbox::new(("choix", f << 32 | i)).checked(self.picked.contains(&item.path)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if !this.picked.remove(&path) {
                                this.picked.insert(path.clone());
                            }
                            cx.notify();
                        }),
                    ))
                    .child(div().flex_1().min_w_0().truncate().child(self.short(item)))
                    .child(div().flex_none().text_color(p.ink3).child(item.newest.map(human_date).unwrap_or_default()))
                    .child(div().w(px(76.)).flex_none().text_right().text_color(p.ink2).child(human_size(item.size)))
                    .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            cx.emit(Asked::Show(show.clone()));
                        }
                    }))
            }
        };
        Some(div().h(px(ROW)).w_full().px_2().py(px(1.)).child(row).into_any_element())
    }
}

impl Render for Cleanup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let base = div().size_full().flex().flex_col().text_size(px(13.)).text_color(p.ink).child(
            div()
                .px_5()
                .pt_5()
                .pb_3()
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Faire le ménage"))
                .child(div().pt_1().text_color(p.ink2).child(
                    "Coche ce qui peut partir. Tout va à la corbeille et peut revenir ; la place est rendue quand elle est vidée.",
                )),
        );
        let middle = || div().flex_1().flex().flex_col().items_center().justify_center().gap_3().text_color(p.ink2);
        let Some(families) = &self.families else {
            let seen = self.seen.load(Relaxed) as usize;
            return base.child(
                middle()
                    .child(Spinner::new().color(p.fil))
                    .child(format!("{} mesurés", count(seen, "fichier", "fichiers"))),
            );
        };
        let body = if families.is_empty() {
            middle().child("Rien à ranger : c’est déjà propre.")
        } else {
            let rows = self.rows();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "menage",
                        rows.len(),
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range.filter_map(|at| this.row(*rows.get(at)?, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .child(Scrollbar::vertical(&self.scroll))
        };
        let (n, size) = self.chosen().fold((0, 0), |(n, size), item| (n + 1, size + item.size));
        let (bin, inside) = self.bin;
        base.child(body).child(
            div()
                .p_4()
                .pl_5()
                .gap_3()
                .flex()
                .items_center()
                .child(div().flex_1().text_color(p.ink2).child(match inside {
                    0 => "La corbeille est vide.".to_string(),
                    _ => format!("La corbeille garde {}.", human_size(bin)),
                }))
                .child(
                    Button::new("vider")
                        .ghost()
                        .disabled(inside == 0)
                        .label("Vider la corbeille…")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::EmptyBin))),
                )
                .child(
                    Button::new("ranger")
                        .primary()
                        .disabled(n == 0)
                        .label(match n {
                            0 => "Mettre à la corbeille".to_string(),
                            n => format!(
                                "Mettre {} à la corbeille ({})",
                                count(n, "élément", "éléments"),
                                human_size(size)
                            ),
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.emit(Asked::Trash(this.chosen().map(|item| item.path.clone()).collect()));
                        })),
                ),
        )
    }
}
