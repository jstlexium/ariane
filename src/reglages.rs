//! Préférences et état retrouvés au prochain lancement.

use std::path::PathBuf;

use ariane_core::entree::{Sort, SortKey};
use ariane_core::fil;
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

use crate::theme::Mode;

const FILE: &str = "reglages.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    #[default]
    List,
    Grid,
    Columns,
    Map,
}

impl View {
    /// La vue Espace part toujours des plus gros ; les autres gardent le tri choisi.
    pub fn sort(self, chosen: Sort) -> Sort {
        if self == View::Map { Sort { key: SortKey::Size, descending: true } } else { chosen }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Mode,
    pub hidden: bool,
    /// Mesure automatique des dossiers dans la liste.
    pub sizes: bool,
    /// Relire et comparer chaque copie.
    pub verify: bool,
    /// Pour les petits PC : ni animation, ni transparence, ni décor, ni mesure automatique.
    pub performance: bool,
    pub panel: bool,
    pub view: View,
    /// Dans la vue Espace, des planètes plutôt que la carte.
    pub planets: bool,
    /// Dans la vue Espace, les planètes ou la carte sous l'arborescence.
    pub overview: bool,
    pub sort: Sort,
    /// Tri dans les dossiers personnels (Documents, Images…) et ce qu'ils contiennent.
    pub personal_sort: Sort,
    /// Dans la vue Espace, un ciel de nuit plutôt que le fond d'Ariane.
    pub sky: bool,
    pub pins: Vec<PathBuf>,
    /// Les premiers pas ont été vus.
    pub welcomed: bool,
    /// Onglets ouverts, par volet.
    pub tabs: Vec<Vec<PathBuf>>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Mode::System,
            hidden: false,
            sizes: true,
            verify: false,
            performance: false,
            panel: true,
            view: View::List,
            planets: true,
            overview: true,
            // Ce qui vient d'arriver se voit en premier.
            sort: Sort { key: SortKey::Modified, descending: true },
            personal_sort: Sort { key: SortKey::Kind, descending: false },
            sky: true,
            pins: Vec::new(),
            welcomed: false,
            tabs: Vec::new(),
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub fn load(cx: &mut App) {
        cx.set_global(fil::load::<Settings>(FILE));
    }

    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    /// Planètes demandées, et permises par le mode performance.
    pub fn shows_planets(&self) -> bool {
        self.planets && !self.performance
    }

    pub fn change(cx: &mut App, edit: impl FnOnce(&mut Settings)) {
        edit(cx.global_mut::<Settings>());
        if let Err(error) = fil::save(FILE, Settings::get(cx)) {
            eprintln!("Réglages non enregistrés : {error}");
        }
    }
}
