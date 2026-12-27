//! Les premiers pas : quelques étapes au premier lancement, à revoir quand on veut.

use std::time::Duration;

use ariane_core::win;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::icones;
use crate::reglages::Settings;
use crate::theme::{self, Mode, palette};
use crate::views::{segment, segments};
use crate::{ThemeDark, ThemeLight, ThemeSystem, TogglePerformance, ToggleWinE};

const STEPS: [&str; 4] = ["Bienvenue", "Apparence", "Raccourci", "C’est prêt"];

/// Fini, en ouvrant ou non l'analyse du disque.
pub struct Done {
    pub space: bool,
}

#[derive(Default)]
pub struct FirstSteps {
    pub step: usize,
}

impl EventEmitter<Done> for FirstSteps {}

impl FirstSteps {
    pub fn go(&mut self, to: usize, cx: &mut Context<Self>) {
        if to < STEPS.len() {
            self.step = to;
            cx.notify();
        }
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        if self.step + 1 == STEPS.len() { cx.emit(Done { space: false }) } else { self.go(self.step + 1, cx) }
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.go(self.step.saturating_sub(1), cx);
    }

    /// Le fil : un nœud par étape, rouge jusqu'à celle où l'on est.
    fn thread(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let knots = STEPS.iter().enumerate().map(|(i, name)| {
            let (past, here) = (i <= self.step, i == self.step);
            let color = if past { p.fil } else { p.ink3 };
            let dot = div().size(px(11.)).rounded_full().border_2().border_color(color).when(here, |dot| dot.bg(color));
            div()
                .flex()
                .items_center()
                .gap_2()
                .when(i > 0, |step| step.child(div().w(px(26.)).h(px(2.)).bg(color)))
                .child(
                    div()
                        .id(("etape", i))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(if here { p.ink } else { p.ink3 })
                        .when(here, |step| step.font_weight(FontWeight::SEMIBOLD))
                        .child(dot)
                        .child(*name)
                        .on_click(cx.listener(move |this, _, _, cx| this.go(i, cx))),
                )
        });
        let knots: Vec<_> = knots.collect();
        div().flex().items_center().gap_2().children(knots)
    }

    fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let point = |icon: IconName, color: Hsla, title: &'static str, text: &'static str| {
            line(
                Icon::new(icon).size(px(20.)).text_color(color).into_any_element(),
                title,
                text,
                div().into_any_element(),
                p,
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(point(
                IconName::GitCommitVertical,
                p.fil,
                "Tout s’annule",
                "Ctrl+Z défait chaque action, même demain.",
            ))
            .child(point(
                IconName::Orbit,
                p.accent,
                "L’espace se voit",
                "Ton disque en système solaire : le plus gros saute aux yeux.",
            ))
            .child(point(
                IconName::Search,
                p.accent,
                "Tout se trouve",
                "Ctrl+K va à un dossier, un fichier ou une commande.",
            ))
    }

    fn look(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let settings = Settings::get(cx).clone();
        let light = Switch::new("performance")
            .checked(settings.performance)
            .on_click(|_, window, cx| window.dispatch_action(Box::new(TogglePerformance), cx));
        let icon = |icon: IconName| Icon::new(icon).size(px(20.)).text_color(p.accent).into_any_element();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(line(
                icon(IconName::Palette),
                "Couleurs",
                "Celles de Windows, ou les tiennes.",
                colors(settings.theme, p).into_any_element(),
                p,
            ))
            .child(line(
                icon(IconName::Zap),
                "Mode performance",
                "Pour un petit PC : sans animations, transparence ni planètes.",
                light.into_any_element(),
                p,
            ))
    }

    fn shortcut(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let key = |name: &'static str| {
            div()
                .min_w(px(58.))
                .h(px(52.))
                .px_4()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .bg(p.hover)
                .border_1()
                .border_b_3()
                .border_color(p.line)
                .text_size(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name)
        };
        let on = win::has_win_e();
        let switch =
            Switch::new("win-e").checked(on).on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleWinE), cx));
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .pt_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(key("Win"))
                    .child(div().text_color(p.ink3).text_size(px(18.)).child("+"))
                    .child(key("E"))
                    .child(Icon::new(IconName::ArrowRight).size(px(20.)).text_color(p.ink3))
                    .child(if on {
                        icones::draw(include_bytes!("../assets/logo.svg"), 52., cx).into_any_element()
                    } else {
                        icones::draw(icones::FOLDER, 52., cx).into_any_element()
                    }),
            )
            .child(line(
                Icon::new(IconName::Keyboard).size(px(20.)).text_color(p.accent).into_any_element(),
                "Ouvrir Ariane avec Win+E",
                "À la place de l’Explorateur de Windows, qui reste installé.",
                switch.into_any_element(),
                p,
            ))
    }

    fn ready(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let keys = [
            ("Ctrl+K", "Aller à un dossier, ou lancer une commande"),
            ("Ctrl+4", "Voir ce qui prend la place"),
            ("Ctrl+M", "Faire le ménage"),
            ("Ctrl+Z", "Annuler, à tout moment"),
        ];
        div().flex().flex_col().gap_3().pt_1().children(keys.map(|(key, text)| {
            div()
                .flex()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .w(px(76.))
                        .py(px(4.))
                        .flex()
                        .justify_center()
                        .rounded(px(7.))
                        .bg(p.hover)
                        .text_size(px(13.))
                        .child(key),
                )
                .child(div().text_color(p.ink2).child(text))
        }))
    }
}

/// Le choix des couleurs, commun aux premiers pas et aux paramètres.
pub fn colors(now: Mode, p: theme::Palette) -> Div {
    let choice = |id: &'static str, icon: IconName, mode: Mode, action: fn() -> Box<dyn Action>| {
        segment(id, icon, Some(id), now == mode, p).on_click(move |_, window, cx| window.dispatch_action(action(), cx))
    };
    segments(p)
        .child(choice("Windows", IconName::Monitor, Mode::System, || Box::new(ThemeSystem)))
        .child(choice("Clair", IconName::Sun, Mode::Light, || Box::new(ThemeLight)))
        .child(choice("Sombre", IconName::Moon, Mode::Dark, || Box::new(ThemeDark)))
}

/// Une ligne : une icône, un titre et son explication, et de quoi agir à droite.
pub fn line(icon: AnyElement, title: &'static str, text: &'static str, act: AnyElement, p: theme::Palette) -> Div {
    div()
        .w_full()
        .py_2()
        .flex()
        .items_center()
        .gap_4()
        .child(div().flex_none().child(icon))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(px(13.)).text_color(p.ink2).child(text)),
        )
        .child(div().flex_none().child(act))
}

impl Render for FirstSteps {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let last = self.step + 1 == STEPS.len();
        let (title, body) = match self.step {
            0 => ("Bienvenue dans Ariane", self.welcome(cx)),
            1 => ("À ton goût", self.look(cx)),
            2 => ("Un raccourci pour l’ouvrir", self.shortcut(cx)),
            _ => ("C’est prêt", self.ready(cx)),
        };
        div()
            .size_full()
            .p_6()
            .flex()
            .flex_col()
            .gap_5()
            .text_size(px(14.))
            .text_color(p.ink)
            .child(self.thread(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(self.step == 0, |head| {
                        head.child(icones::draw(include_bytes!("../assets/logo.svg"), 44., cx))
                    })
                    .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(title)),
            )
            .child(div().flex_1().min_h_0().child(body.relative().with_animation(
                ("glisse", self.step),
                Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
                |body, t| body.opacity(t).left(px(20. * (1. - t))),
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(!last, |row| {
                        row.child(Button::new("passer").ghost().label("Passer").on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(Done { space: false });
                        })))
                    })
                    .child(div().flex_1())
                    .when(self.step > 0, |row| {
                        row.child(
                            Button::new("retour")
                                .ghost()
                                .label("Retour")
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        )
                    })
                    .when(last, |row| {
                        row.child(
                            Button::new("analyser")
                                .label("Analyser mon disque")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Done { space: true }))),
                        )
                    })
                    .child(
                        Button::new("suite")
                            .primary()
                            .label(if last { "Commencer" } else { "Continuer" })
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    ),
            )
    }
}
