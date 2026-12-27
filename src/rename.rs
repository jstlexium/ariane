//! Renommer ensemble : les noms sont un texte que l'on modifie, vérifié à chaque frappe.

use std::path::PathBuf;

use ariane_core::renommage;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::folder_name;
use crate::theme::palette;

type Moves = Vec<(PathBuf, PathBuf)>;

pub struct RenameMany {
    paths: Vec<PathBuf>,
    text: Entity<TextareaState>,
    find: Entity<InputState>,
    with: Entity<InputState>,
    pattern: Entity<InputState>,
    regex: bool,
    /// Un nom par ligne, tel qu'il est écrit.
    names: Vec<String>,
    plan: Result<Moves, Vec<(usize, String)>>,
    /// Refus de l'expression régulière.
    refused: Option<String>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

/// Les renommages à faire ; vide si l'on renonce.
impl EventEmitter<Moves> for RenameMany {}

impl RenameMany {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let names: Vec<String> = paths.iter().map(|path| folder_name(path)).collect();
        let text = cx.new(|cx| {
            let mut text = TextareaState::new(window, cx).soft_wrap(false);
            text.set_value(names.join("\n"), window, cx);
            text
        });
        text.update(cx, |text, cx| text.focus(window, cx));
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let (find, with) = (field("Chercher", window, cx), field("Remplacer par", window, cx));
        let pattern = field("Vacances {n:3}", window, cx);
        let enter = |event: &InputEvent| matches!(event, InputEvent::PressEnter { .. });
        let subscriptions = vec![
            // Les deux colonnes défilent ensemble.
            cx.observe(&text, |this, text, cx| {
                let y = text.read(cx).scroll_offset().y;
                this.scroll.0.borrow().base_handle.set_offset(point(px(0.), y));
                cx.notify();
            }),
            cx.subscribe(&text, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.check(cx);
                }
            }),
            cx.subscribe_in(&with, window, move |this, _, event, window, cx| {
                if enter(event) {
                    this.replace(window, cx);
                }
            }),
            cx.subscribe_in(&pattern, window, move |this, _, event, window, cx| {
                if enter(event) {
                    this.apply_pattern(window, cx);
                }
            }),
        ];
        RenameMany {
            paths,
            text,
            find,
            with,
            pattern,
            regex: false,
            names,
            plan: Ok(Vec::new()),
            refused: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        self.names = self.text.read(cx).value().trim_end_matches('\n').split('\n').map(String::from).collect();
        self.plan = renommage::plan(&self.paths, &self.names);
        self.refused = None;
        cx.notify();
    }

    fn write(&mut self, names: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.set_value(names.join("\n"), window, cx));
        self.check(cx);
    }

    fn replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (find, with) = (self.find.read(cx).value(), self.with.read(cx).value());
        match renommage::replace(&self.names, &find, &with, self.regex, false) {
            Ok(names) => self.write(names, window, cx),
            Err(why) => {
                self.refused = Some(why);
                cx.notify();
            }
        }
    }

    fn apply_pattern(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pattern = self.pattern.read(cx).value();
        if !pattern.trim().is_empty() {
            self.write(renommage::template(&self.paths, &pattern), window, cx);
        }
    }

    fn row(&self, at: usize, cx: &App) -> AnyElement {
        let p = palette(cx);
        let old = self.paths.get(at).map(|path| folder_name(path)).unwrap_or_default();
        let new = self.names.get(at).cloned().unwrap_or_default();
        let problem = match &self.plan {
            Err(problems) => problems.iter().find(|(line, _)| *line == at).map(|(_, why)| why.clone()),
            Ok(_) => None,
        };
        let changed = old != new;
        div()
            // Même hauteur de ligne que le texte, pour que les noms se fassent face.
            .h(px(18.))
            .w_full()
            .px_3()
            .gap_3()
            .flex()
            .items_center()
            .child(div().w(px(26.)).flex_none().text_right().text_color(p.ink3).child((at + 1).to_string()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.ink3)
                    .when(changed, |old| old.line_through())
                    .child(old),
            )
            .child(
                div().flex_1().min_w_0().truncate().text_color(if problem.is_some() { p.danger } else { p.ink }).child(
                    match (problem, changed) {
                        (Some(why), _) => why,
                        (None, true) => new,
                        (None, false) => String::new(),
                    },
                ),
            )
            .into_any_element()
    }
}

impl Render for RenameMany {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let rows = self.paths.len().max(self.names.len());
        let changes = self.names.iter().zip(&self.paths).filter(|(name, path)| folder_name(path) != **name).count();
        let status = match (&self.refused, &self.plan) {
            (Some(why), _) => why.clone(),
            (None, Err(problems)) if problems.len() == 1 => "1 nom à corriger".into(),
            (None, Err(problems)) => format!("{} noms à corriger", problems.len()),
            (None, Ok(_)) if changes == 0 => "Modifie les noms à gauche, un par ligne".into(),
            _ => String::new(),
        };
        let bad = self.refused.is_some() || self.plan.is_err();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .text_color(p.ink)
            .child(
                div()
                    .p_4()
                    .gap_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Renommer ensemble"))
                    .child(div().flex_1())
                    .child(div().w(px(150.)).child(Input::new(&self.find).small()))
                    .child(div().w(px(150.)).child(Input::new(&self.with).small()))
                    .child(Checkbox::new("regex").label("Regex").checked(self.regex).small().on_click(cx.listener(
                        |this, on: &bool, _, cx| {
                            this.regex = *on;
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("remplacer")
                            .label("Remplacer")
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| this.replace(window, cx))),
                    )
                    .child(div().w(px(1.)).h(px(20.)).bg(p.line))
                    .child(div().w(px(170.)).child(Input::new(&self.pattern).small()))
                    .child(
                        Button::new("modele")
                            .label("Appliquer le modèle")
                            .small()
                            .outline()
                            .tooltip("{nom} nom actuel, {n} numéro, {n:3} numéro sur 3 chiffres, {ext} extension, {date} jour")
                            .on_click(cx.listener(|this, _, window, cx| this.apply_pattern(window, cx))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .border_t_1()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .w(relative(0.45))
                            .h_full()
                            .border_r_1()
                            .border_color(p.line)
                            .bg(p.surface)
                            .child(Textarea::new(&self.text).appearance(false).h(relative(1.))),
                    )
                    .child(
                        div().flex_1().min_w_0().h_full().pt(px(9.)).child(
                            uniform_list(
                                "noms",
                                rows,
                                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                    range.map(|at| this.row(at, cx)).collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.scroll)
                            .size_full(),
                        ),
                    ),
            )
            .child(
                div()
                    .p_3()
                    .gap_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(div().flex_1().text_color(if bad { p.danger } else { p.ink2 }).child(status))
                    .child(
                        Button::new("renoncer").label("Annuler").ghost().on_click(cx.listener(|_, _, _, cx| cx.emit(Vec::new()))),
                    )
                    .child(
                        Button::new("renommer")
                            .primary()
                            .disabled(bad || changes == 0)
                            .label(match changes {
                                0 | 1 => "Renommer".to_string(),
                                n => format!("Renommer {n} éléments"),
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                // Le dossier a pu changer depuis la dernière frappe.
                                this.check(cx);
                                if let Ok(moves) = &this.plan {
                                    cx.emit(moves.clone());
                                }
                            })),
                    ),
            )
    }
}
