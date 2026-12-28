//! Le lasso : appuyer dans le vide et tirer choisit tout ce que le rectangle touche.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use ariane_core::entree::Entry;
use gpui_kit::*;

use crate::browser::{Browser, Event, Place};
use crate::espace::LINE;
use crate::reglages::View;
use crate::theme::Palette;
use crate::views::{ROW, TILE_GAP, TILE_HEIGHT, TILE_WIDTH};

/// Marge à gauche des tuiles de la grille.
const EDGE: f32 = 12.;

pub struct Lasso {
    /// Départ, mesuré depuis le haut du contenu : il suit le défilement.
    from: Point<Pixels>,
    pointer: Point<Pixels>,
    /// Ce qui était choisi avant, gardé avec Ctrl ou Maj.
    kept: HashSet<PathBuf>,
    covered: Vec<usize>,
    _scrolling: Task<()>,
}

/// Les lignes à l'écran : leur défilement, leur hauteur, les colonnes de la grille, leur nombre.
type Field = (UniformListScrollHandle, f32, Option<usize>, usize);

impl Browser {
    fn field(&self) -> Option<Field> {
        if !matches!(self.place, Place::Folder(_) | Place::Bin) {
            return None;
        }
        if self.in_space() {
            let tree = self.map.as_ref()?.shown_tree()?;
            return Some((tree.scroll.clone(), LINE.into(), None, tree.branches.len()));
        }
        let (row, columns) =
            if self.view == View::Grid { (TILE_HEIGHT, Some(self.columns.max(1))) } else { (ROW, None) };
        Some((self.scroll.clone(), row.into(), columns, self.shown.len()))
    }

    pub fn start_lasso(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some((scroll, _, _, count)) = self.field() else { return };
        let list = scroll.0.borrow().base_handle.clone();
        if count == 0 || !list.bounds().contains(&event.position) {
            return;
        }
        let keep = event.modifiers.control || event.modifiers.shift;
        // Hors de la liste, elle défile, d'autant plus vite que le pointeur est loin.
        let scrolling = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                if this.update(cx, |this, cx| this.scroll_lasso(cx)).is_err() {
                    return;
                }
            }
        });
        self.lasso = Some(Lasso {
            from: event.position - list.bounds().origin - list.offset(),
            pointer: event.position,
            kept: if keep { self.selected.clone() } else { HashSet::new() },
            covered: Vec::new(),
            _scrolling: scrolling,
        });
        cx.notify();
    }

    fn scroll_lasso(&mut self, cx: &mut Context<Self>) {
        let (Some(lasso), Some((scroll, ..))) = (&self.lasso, self.field()) else { return };
        let list = scroll.0.borrow().base_handle.clone();
        let (y, area, at) = (lasso.pointer.y, list.bounds(), list.offset());
        let out = f32::from((y - area.bottom()).max(px(0.)) + (y - area.top()).min(px(0.)));
        if self.swept && out != 0. {
            let speed = (2. + out * out / 40.).min(f32::from(area.size.height) / 3.).copysign(out);
            list.set_offset(point(at.x, (at.y - px(speed)).clamp(-list.max_offset().y, px(0.))));
        }
        // La molette a aussi pu bouger la liste.
        self.sweep(cx);
    }

    fn sweep(&mut self, cx: &mut Context<Self>) {
        let (Some(lasso), Some((scroll, row, columns, count))) = (&self.lasso, self.field()) else { return };
        let list = scroll.0.borrow().base_handle.clone();
        let to = lasso.pointer - list.bounds().origin - list.offset();
        // Une main qui tremble pendant un clic ne tire pas un lasso.
        if !self.swept && (to - lasso.from).magnitude() < 4. {
            return;
        }
        let covered = covered(lasso.from.map(f32::from), to.map(f32::from), count, row, columns);
        if self.swept && covered == lasso.covered {
            return;
        }
        self.swept = true;
        self.selected = lasso.kept.clone();
        if self.in_space() {
            self.pick_covered(&covered);
        } else {
            let shown = covered.iter().filter_map(|at| self.shown.get(*at));
            self.selected.extend(shown.map(|i| self.entries[*i].path.clone()));
            (self.cursor, self.anchor) = (covered.last().copied(), covered.first().copied());
        }
        if let Some(lasso) = &mut self.lasso {
            lasso.covered = covered;
        }
        cx.emit(Event::Selection);
        cx.notify();
    }

    /// Dans l'arborescence, un dossier emporte ce qu'il contient, et la racine ne se prend pas au lasso.
    fn pick_covered(&mut self, covered: &[usize]) {
        let Some(tree) = self.map.as_ref().and_then(|map| map.shown_tree()) else { return };
        let mut paths: Vec<PathBuf> = Vec::new();
        for branch in covered.iter().filter_map(|at| tree.branches.get(*at)) {
            let inside = paths.last().is_some_and(|above| branch.path.starts_with(above));
            if branch.depth > 0 && !branch.crumbs && !inside {
                paths.push(branch.path.clone());
            }
        }
        self.selected.extend(paths.iter().cloned());
        self.picked.retain(|entry| self.selected.contains(&entry.path));
        let known: HashSet<PathBuf> = self.picked.iter().map(|entry| entry.path.clone()).collect();
        let new = paths.iter().filter(|path| !known.contains(*path));
        self.picked.extend(new.filter_map(|path| Entry::from_path(path).ok()));
    }

    /// Suit la souris partout dans la fenêtre et dessine le rectangle.
    pub fn lasso_layer(&self, p: Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let lasso = self.lasso.as_ref()?;
        let (scroll, ..) = self.field()?;
        let list = scroll.0.borrow().base_handle.clone();
        let (from, to, swept) = (lasso.from, lasso.pointer, self.swept);
        let (moves, ends) = (cx.entity().downgrade(), cx.entity().downgrade());
        let layer = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if swept {
                    let area = list.bounds();
                    let shape = Bounds::from_corners(from + area.origin + list.offset(), to);
                    let shape = Bounds::from_corners(
                        point(shape.left().min(shape.right()), shape.top().min(shape.bottom())),
                        point(shape.left().max(shape.right()), shape.top().max(shape.bottom())),
                    );
                    window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                        window.paint_quad(quad(
                            shape,
                            px(3.),
                            p.accent.opacity(0.18),
                            px(1.),
                            p.accent,
                            BorderStyle::Solid,
                        ));
                    });
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moves.update(cx, |this, cx| {
                            // Bouton relâché sans qu'on le sache : le lasso est fini.
                            if event.pressed_button != Some(MouseButton::Left) {
                                this.lasso = None;
                            } else if let Some(lasso) = &mut this.lasso {
                                lasso.pointer = event.position;
                                this.sweep(cx);
                            }
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = ends.update(cx, |this, cx| {
                            this.lasso = None;
                            cx.notify();
                        });
                    }
                });
            },
        );
        Some(layer.absolute().size_full())
    }
}

/// Les éléments que touche le rectangle entre `a` et `b`, mesurés depuis le haut du contenu.
fn covered(a: Point<f32>, b: Point<f32>, count: usize, row: f32, columns: Option<usize>) -> Vec<usize> {
    let across = columns.unwrap_or(1);
    let (sides, gap) = match columns {
        Some(_) => {
            let first = ((a.x.min(b.x) - EDGE) / TILE_WIDTH).max(0.) as usize;
            let end = ((a.x.max(b.x) - EDGE) / TILE_WIDTH).ceil().clamp(0., across as f32) as usize;
            (first..end, TILE_GAP)
        }
        None => (0..1, 0.),
    };
    let first = ((a.y.min(b.y) + gap) / row).max(0.) as usize;
    let end = (a.y.max(b.y) / row).ceil().clamp(0., count.div_ceil(across) as f32) as usize;
    (first..end).flat_map(|line| sides.clone().map(move |x| line * across + x)).filter(|at| *at < count).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_lasso_takes_what_it_touches_and_nothing_else() {
        let list = |a, b| covered(point(300., a), point(10., b), 5, 34., None);
        assert_eq!(list(40., 70.), [1, 2]);
        assert_eq!(list(70., 40.), [1, 2]);
        assert_eq!(list(150., 9000.), [4]);
        assert_eq!(list(60., -500.), [0, 1]);
        assert!(list(200., 400.).is_empty());
        // Grille de 3 colonnes, 8 tuiles.
        let grid = |a: (f32, f32), b: (f32, f32)| covered(point(a.0, a.1), point(b.0, b.1), 8, 142., Some(3));
        assert_eq!(grid((150., 10.), (290., 150.)), [1, 2, 4, 5]);
        assert_eq!(grid((900., 300.), (150., 200.)), [4, 5, 7]);
        assert!(grid((900., 10.), (500., 300.)).is_empty());
        assert!(grid((2., 10.), (8., 300.)).is_empty());
        // Partir du vide entre deux rangées ne prend pas celle du dessus.
        assert_eq!(grid((20., 138.), (30., 160.)), [3]);
    }
}
