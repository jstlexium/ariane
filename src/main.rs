#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod arbre;
mod browser;
mod carte;
mod cleanup;
mod duplicates;
mod espace;
mod icones;
mod images;
mod lasso;
mod menus;
mod palette;
mod parametres;
mod premiers_pas;
mod preview;
mod reglages;
mod rename;
mod shell;
mod systeme;
mod theme;
mod transfers;
mod views;

use std::path::PathBuf;
use std::time::Duration;

use ariane_core::visites::Visits;
use ariane_core::{fil, win};
use gpui_kit::*;

pub use gpui_kit::component;

/// Ce que l'accueil, la barre latérale et la palette montrent.
pub struct Lieux {
    pub drives: Vec<win::Drive>,
    pub folders: Vec<(&'static str, PathBuf)>,
    pub visits: Visits,
}
impl Global for Lieux {}

pub const VISITS: &str = "visites.json";

/// Une commande : la même liste sert aux raccourcis, aux menus et à la palette.
pub struct Command {
    pub label: &'static str,
    pub keys: &'static str,
    /// Vrai si la touche n'agit que dans la liste de fichiers, pas dans un champ de texte.
    in_list: bool,
    pub action: fn() -> Box<dyn Action>,
}

macro_rules! commands {
    ($($action:ident, $label:literal, $keys:literal, $in_list:literal;)*) => {
        actions!(ariane, [$($action),*]);
        pub const COMMANDS: &[Command] = &[$(Command {
            label: $label,
            keys: $keys,
            in_list: $in_list,
            action: || Box::new($action),
        }),*];
    };
}

commands! {
    Open, "Ouvrir", "enter", true;
    OpenInTab, "Ouvrir dans un nouvel onglet", "ctrl-enter", true;
    Look, "Aperçu en grand", "space", true;
    Palette, "Aller à, ou faire…", "ctrl-k", false;
    EditPath, "Taper un chemin", "ctrl-l", false;
    Filter, "Filtrer le dossier", "ctrl-f", false;
    Back, "Retour", "alt-left", false;
    Forward, "Suivant", "alt-right", false;
    Up, "Remonter d’un dossier", "alt-up", false;
    DownTrail, "Redescendre le long du fil", "alt-down", false;
    CopyFiles, "Copier", "ctrl-c", true;
    CutFiles, "Couper", "ctrl-x", true;
    PasteFiles, "Coller", "ctrl-v", true;
    CopyPath, "Copier le chemin", "ctrl-shift-c", false;
    Rename, "Renommer", "f2", true;
    Trash, "Mettre à la corbeille", "delete", true;
    Erase, "Supprimer définitivement", "shift-delete", true;
    NewFolder, "Nouveau dossier", "ctrl-shift-n", false;
    NewFile, "Nouveau fichier", "ctrl-n", false;
    Extract, "Extraire dans un dossier", "", true;
    Zip, "Compresser en ZIP", "", true;
    Undo, "Annuler la dernière action", "ctrl-z", true;
    Redo, "Rétablir", "ctrl-y", true;
    History, "Voir le fil des actions", "ctrl-j", false;
    ToShelf, "Poser sur l’étagère", "ctrl-e", true;
    ToOtherPane, "Copier vers l’autre volet", "f7", true;
    MoveToOtherPane, "Déplacer vers l’autre volet", "f8", true;
    NewTab, "Nouvel onglet", "ctrl-t", false;
    CloseTab, "Fermer l’onglet", "ctrl-w", false;
    ReopenTab, "Rouvrir l’onglet fermé", "ctrl-shift-t", false;
    NextTab, "Onglet suivant", "ctrl-tab", false;
    PreviousTab, "Onglet précédent", "ctrl-shift-tab", false;
    Split, "Un ou deux volets", "f3", false;
    OtherPane, "Passer à l’autre volet", "tab", true;
    ListView, "Vue en liste", "ctrl-1", false;
    GridView, "Vue en grille", "ctrl-2", false;
    ColumnsView, "Vue en colonnes", "ctrl-3", false;
    MapView, "Analyser l’espace", "ctrl-4", false;
    Clean, "Faire le ménage", "ctrl-m", false;
    ShowBin, "Ouvrir la corbeille", "", false;
    Restore, "Restaurer", "", false;
    EmptyBin, "Vider la corbeille", "", false;
    Preview, "Volet d’aperçu", "alt-p", false;
    ToggleHidden, "Afficher les éléments cachés", "ctrl-h", false;
    Refresh, "Relire le dossier", "f5", false;
    Measure, "Mesurer les dossiers", "", false;
    Duplicates, "Chercher les doublons ici", "ctrl-d", false;
    Pin, "Épingler ou détacher", "", false;
    Properties, "Propriétés", "alt-enter", true;
    SystemMenu, "Menu de Windows", "", true;
    Terminal, "Ouvrir un terminal ici", "", false;
    Preferences, "Paramètres", "ctrl-,", false;
    ToggleSizes, "Mesurer les dossiers tout seul", "", false;
    ToggleWinE, "Ouvrir Ariane avec Win+E, à la place de l’Explorateur", "", false;
    FirstRun, "Revoir les premiers pas", "", false;
    TogglePerformance, "Mode performance, pour les petits PC", "", false;
    ToggleVerify, "Vérifier chaque copie", "", false;
    ThemeSystem, "Couleurs de Windows", "", false;
    ThemeLight, "Couleurs claires", "", false;
    ThemeDark, "Couleurs sombres", "", false;
    Escape, "Annuler", "escape", false;
}

// Se déplacer dans la liste : trop banal pour la palette.
actions!(
    ariane,
    [MoveUp, MoveDown, ExtendUp, ExtendDown, MoveLeft, MoveRight, PageUp, PageDown, MoveFirst, MoveLast, SelectAll]
);

/// « ctrl-shift-n » devient « Ctrl+Maj+N ».
pub fn keys_in_french(keys: &str) -> String {
    let word = |key: &str| match key {
        "ctrl" => "Ctrl".into(),
        "alt" => "Alt".into(),
        "shift" => "Maj".into(),
        "enter" => "Entrée".into(),
        "space" => "Espace".into(),
        "delete" => "Suppr".into(),
        "escape" => "Échap".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "tab" => "Tab".into(),
        other => other.to_uppercase(),
    };
    keys.split('-').map(word).collect::<Vec<String>>().join("+")
}

fn bind_keys(cx: &mut App) {
    let list: std::rc::Rc<KeyBindingContextPredicate> = KeyBindingContextPredicate::parse("Fichiers").unwrap().into();
    let bind = |keys: &str, action: Box<dyn Action>, in_list: bool, cx: &App| {
        // « Équivalents » : la touche est prise à sa place sur le clavier, donc Ctrl+1 marche en AZERTY.
        KeyBinding::load(keys, action, in_list.then(|| list.clone()), true, None, cx).unwrap()
    };
    let more: &[(&str, Box<dyn Action>, bool)] = &[
        ("up", Box::new(MoveUp), true),
        ("down", Box::new(MoveDown), true),
        ("shift-up", Box::new(ExtendUp), true),
        ("shift-down", Box::new(ExtendDown), true),
        ("left", Box::new(MoveLeft), true),
        ("right", Box::new(MoveRight), true),
        ("pageup", Box::new(PageUp), true),
        ("pagedown", Box::new(PageDown), true),
        ("home", Box::new(MoveFirst), true),
        ("end", Box::new(MoveLast), true),
        ("ctrl-a", Box::new(SelectAll), true),
        ("backspace", Box::new(Up), true),
        ("ctrl-shift-z", Box::new(Redo), true),
        ("ctrl-p", Box::new(Palette), false),
        ("alt-d", Box::new(EditPath), false),
    ];
    let mut bindings: Vec<KeyBinding> =
        more.iter().map(|(keys, action, in_list)| bind(keys, action.boxed_clone(), *in_list, cx)).collect();
    for command in COMMANDS.iter().filter(|command| !command.keys.is_empty()) {
        bindings.push(bind(command.keys, (command.action)(), command.in_list, cx));
        // Le même chiffre sur le pavé numérique, et la virgule là où elle est écrite.
        if command.keys.ends_with(|c: char| c.is_ascii_digit() || c == ',') && command.keys.starts_with("ctrl") {
            bindings.push(KeyBinding::load(command.keys, (command.action)(), None, false, None, cx).unwrap());
        }
    }
    cx.bind_keys(bindings);
}

fn main() {
    // Lancés par Windows et par l'installateur, sans fenêtre.
    let quiet = match std::env::args().nth(1).as_deref() {
        Some("--win-e") => Some(win::serve_win_e()),
        Some("--win-e-on") => Some(win::set_win_e(true).map(drop)),
        Some("--win-e-off") => Some(if win::has_win_e() { win::set_win_e(false).map(drop) } else { Ok(()) }),
        _ => None,
    };
    if let Some(done) = quiet {
        std::process::exit(done.is_err().into());
    }
    // « ariane chemin » ouvre ce dossier, ou montre ce fichier dans le sien.
    let asked: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .filter_map(|arg| std::path::absolute(arg).ok())
        .filter(|path| path.exists())
        .collect();
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        component::set_locale("fr");
        reglages::Settings::load(cx);
        theme::apply(cx);
        images::init(cx);
        cx.set_global(browser::SizeCache::default());
        cx.set_global(Lieux { drives: win::drives(), folders: win::known_folders(), visits: fil::load(VISITS) });
        bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.background_spawn(async { ariane_core::archives::clean() }).detach();
        // Clés branchées, disques montés : l'état des disques est relu de temps en temps.
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let drives = cx.background_spawn(async { win::drives() }).await;
                cx.update(|cx| {
                    if cx.global::<Lieux>().drives != drives {
                        cx.global_mut::<Lieux>().drives = drives;
                        cx.refresh_windows();
                    }
                });
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1320.), px(840.)), cx)),
            window_min_size: Some(size(px(760.), px(480.))),
            // Rend la fenêtre translucide ; `theme::backdrop` remplace ensuite Mica par un vrai flou.
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            ..component::TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title("Ariane");
            cx.new(|cx| shell::Shell::new(asked, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
