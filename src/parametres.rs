//! Les paramètres : un onglet, avec ses catégories à gauche et sa recherche.

use ariane_core::entree::Kind;
use ariane_core::{fold_str, win};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::Browser;
use crate::premiers_pas::{colors, line};
use crate::reglages::Settings;
use crate::theme::{kind_color, palette};
use crate::views::{segment, segments};
use crate::*;

const SECTIONS: [(&str, IconName, Kind); 5] = [
    ("Apparence", IconName::Palette, Kind::Image),
    ("Fichiers", IconName::Folder, Kind::Folder),
    ("Windows", IconName::Monitor, Kind::App),
    ("Raccourcis", IconName::Keyboard, Kind::Code),
    ("À propos", IconName::Info, Kind::Audio),
];

/// Tous les mots tapés sont là, sans regarder les accents ni les majuscules.
fn found(typed: &str, texts: &[&str]) -> bool {
    let text = fold_str(&texts.join(" "));
    fold_str(typed).split_whitespace().all(|word| text.contains(word))
}

impl Browser {
    pub fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let typed = self.filter.read(cx).value().trim().to_string();
        let narrow = self.map_area.w < 640.;
        let sections = SECTIONS.iter().enumerate().map(|(i, (name, icon, kind))| {
            let on = typed.is_empty() && i == self.section;
            div()
                .id(("section", i))
                .h(px(34.))
                .px_3()
                .gap(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_color(if on { p.ink } else { p.ink2 })
                .when(on, |row| row.bg(p.select))
                .when(!on, |row| row.hover(|style| style.bg(p.hover).text_color(p.ink)))
                .child(Icon::new(*icon).size(px(17.)).flex_none().text_color(kind_color(*kind, cx)))
                .child(*name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.section = i;
                    // Une recherche en cours cacherait la catégorie choisie.
                    this.escape(window, cx);
                }))
        });
        let sections: Vec<_> = sections.collect();
        let search = div()
            // Le corps de l'onglet reprendrait le clavier au champ.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Input::new(&self.filter)
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).size(px(15.)).text_color(p.ink3)),
            );
        let mut groups = Vec::new();
        for (i, (name, ..)) in SECTIONS.iter().enumerate() {
            if typed.is_empty() && i != self.section {
                continue;
            }
            let rows = self.section_rows(i, &typed, cx);
            if !rows.is_empty() {
                groups.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().pb_1().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(*name))
                        .children(rows),
                );
            }
        }
        let none = groups.is_empty();
        div()
            .size_full()
            .max_w(px(980.))
            .mx_auto()
            .px_4()
            .pt_2()
            .gap_5()
            .flex()
            .when(narrow, |page| page.flex_col())
            .child(
                div().flex_none().flex().flex_col().gap_3().when(!narrow, |side| side.w(px(210.))).child(search).child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .when(narrow, |list| list.flex_wrap())
                        .when(!narrow, |list| list.flex_col())
                        .children(sections),
                ),
            )
            .child(div().id(("reglages", self.section)).flex_1().min_w_0().min_h_0().overflow_y_scroll().child(
                div().pb_6().flex().flex_col().gap_6().children(groups).when(none, |page| {
                    page.child(div().pt_2().text_color(p.ink2).child(format!("Aucun paramètre pour « {typed} ».")))
                }),
            ))
            .into_any_element()
    }

    fn section_rows(&self, section: usize, typed: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let settings = Settings::get(cx).clone();
        let (name, _, kind) = SECTIONS[section];
        let color = kind_color(kind, cx);
        let mut rows = Vec::new();
        let mut row = |icon: IconName, title: &'static str, text: &'static str, act: AnyElement| {
            if found(typed, &[name, title, text]) {
                let icon = Icon::new(icon).size(px(20.)).text_color(color).into_any_element();
                rows.push(card(line(icon, title, text, act, p).py_3(), p));
            }
        };
        let switch = |id: &'static str, label: &'static str, on: bool, action: fn() -> Box<dyn Action>| {
            Switch::new(id)
                .checked(on)
                .accessibility_label(label)
                .on_click(move |_, window, cx| window.dispatch_action(action(), cx))
                .into_any_element()
        };
        let button = |id: &'static str, label: &'static str, action: fn() -> Box<dyn Action>| {
            Button::new(id)
                .label(label)
                .small()
                .outline()
                .on_click(move |_, window, cx| window.dispatch_action(action(), cx))
                .into_any_element()
        };
        match section {
            0 => {
                row(
                    IconName::Palette,
                    "Couleurs",
                    "Claires, sombres, ou celles de Windows.",
                    colors(settings.theme, p).into_any_element(),
                );
                let shape = |id: &'static str, icon: IconName, planets: bool| {
                    segment(id, icon, Some(id), settings.planets == planets, p).on_click(cx.listener(
                        move |_, _, _, cx| {
                            Settings::change(cx, |settings| settings.planets = planets);
                            cx.notify();
                        },
                    ))
                };
                row(
                    IconName::Orbit,
                    "Vue Espace",
                    "La forme des prochaines analyses. Le mode performance montre toujours la carte.",
                    segments(p)
                        .child(shape("Planètes", IconName::Orbit, true))
                        .child(shape("Carte", IconName::LayoutGrid, false))
                        .into_any_element(),
                );
                row(
                    IconName::Sparkles,
                    "Fond étoilé",
                    "Un ciel de nuit derrière la vue Espace. Sinon, le même fond que le reste d’Ariane.",
                    Switch::new("fond-etoile")
                        .checked(settings.sky)
                        .accessibility_label("Fond étoilé")
                        .on_click(|on, _, cx| {
                            let on = *on;
                            Settings::change(cx, |settings| settings.sky = on);
                            cx.refresh_windows();
                        })
                        .into_any_element(),
                );
                row(
                    IconName::Zap,
                    "Mode performance",
                    "Pour un petit PC : sans animations, transparence, planètes ni mesure automatique.",
                    switch("performance", "Mode performance", settings.performance, || Box::new(TogglePerformance)),
                );
            }
            1 => {
                row(
                    IconName::Eye,
                    "Éléments cachés",
                    "Montrer aussi les fichiers et dossiers que Windows cache.",
                    switch("caches", "Éléments cachés", settings.hidden, || Box::new(ToggleHidden)),
                );
                row(
                    IconName::Ruler,
                    "Mesurer les dossiers tout seul",
                    "Affiche la taille des dossiers dans la liste. L’activer coupe le mode performance.",
                    switch(
                        "mesurer",
                        "Mesurer les dossiers tout seul",
                        settings.sizes && !settings.performance,
                        || Box::new(ToggleSizes),
                    ),
                );
                row(
                    IconName::ShieldCheck,
                    "Vérifier chaque copie",
                    "Relit et compare chaque fichier copié. Plus sûr, mais plus lent.",
                    switch("verifier", "Vérifier chaque copie", settings.verify, || Box::new(ToggleVerify)),
                );
            }
            2 => row(
                IconName::Keyboard,
                "Ouvrir Ariane avec Win+E",
                "À la place de l’Explorateur de Windows, qui reste installé.",
                switch("win-e", "Ouvrir Ariane avec Win+E", win::has_win_e(), || Box::new(ToggleWinE)),
            ),
            3 => {
                row(
                    IconName::Search,
                    "Toutes les commandes",
                    "Chercher et lancer une commande, avec ou sans raccourci.",
                    button("commandes", "Ouvrir", || Box::new(Palette)),
                );
                for command in COMMANDS.iter().filter(|command| !command.keys.is_empty()) {
                    let keys = keys_in_french(command.keys);
                    if found(typed, &[name, command.label, &keys]) {
                        let key = div().px_2().py(px(2.)).rounded(px(6.)).bg(p.hover).text_size(px(12.)).child(keys);
                        let row = div().py(px(7.)).flex().items_center().gap_4();
                        rows.push(card(row.child(div().flex_1().min_w_0().child(command.label)).child(key), p));
                    }
                }
            }
            _ => {
                row(
                    IconName::Info,
                    "Ariane",
                    concat!("Version ", env!("CARGO_PKG_VERSION"), ", licence MIT."),
                    div().into_any_element(),
                );
                row(
                    IconName::Sparkles,
                    "Premiers pas",
                    "Revoir les étapes du premier lancement.",
                    button("premiers-pas", "Revoir", || Box::new(FirstRun)),
                );
            }
        }
        rows
    }
}

fn card(row: Div, p: theme::Palette) -> AnyElement {
    row.px_4().rounded(px(10.)).bg(p.surface).border_1().border_color(p.line).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::found;

    #[test]
    fn search_ignores_accents_case_and_order() {
        assert!(found("elements CACHES", &["Fichiers", "Éléments cachés"]));
        assert!(found("copie vérifier", &["Vérifier chaque copie"]));
        assert!(found("", &["Couleurs"]));
        assert!(!found("copie planète", &["Vérifier chaque copie"]));
    }
}
