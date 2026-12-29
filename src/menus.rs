//! Menus du clic droit.

use ariane_core::entree::Kind;
use ariane_core::win;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;

use crate::browser::{Browser, Place};
use crate::theme::palette;
use crate::*;

/// Une ligne de menu, avec son raccourci tel qu'il est écrit sur le clavier.
fn item(label: &'static str, icon: IconName, action: Box<dyn Action>, focus: &FocusHandle) -> PopupMenuItem {
    let focus = focus.clone();
    let keys =
        COMMANDS.iter().find(|command| (command.action)().partial_eq(&*action)).map_or("", |command| command.keys);
    PopupMenuItem::element(move |_, cx| {
        let p = palette(cx);
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_between()
            .gap_6()
            .pl(px(6.))
            .py(px(2.))
            .text_size(px(13.))
            .child(label)
            .child(div().text_size(px(12.)).text_color(p.ink3).child(keys_in_french(keys)))
    })
    .icon(component::Icon::new(icon).size(px(15.)))
    .accessibility_label(label)
    // Passer par `.action` ajouterait le raccourci une seconde fois, en anglais.
    .on_click(move |_, window, cx| {
        focus.focus(window, cx);
        window.dispatch_action(action.boxed_clone(), cx);
    })
}

pub fn files(menu: PopupMenu, browser: &Entity<Browser>, _: &mut Window, cx: &mut App) -> PopupMenu {
    let browser = browser.read(cx);
    let focus = browser.focus.clone();
    let item = |label, icon, action: Box<dyn Action>| item(label, icon, action, &focus);
    let menu = menu.min_w(px(270.));
    if matches!(browser.place, Place::Home | Place::Settings) {
        return menu.item(item("Nouvel onglet", IconName::Plus, Box::new(NewTab))).item(item(
            "Aller à, ou faire…",
            IconName::Search,
            Box::new(Palette),
        ));
    }
    let chosen = browser.chosen();
    if browser.place == Place::Bin {
        if chosen.is_empty() {
            return menu
                .item(item("Vider la corbeille", IconName::Trash, Box::new(EmptyBin)))
                .item(item("Annuler la dernière action", IconName::Undo2, Box::new(Undo)))
                .item(item("Relire le dossier", IconName::RefreshCw, Box::new(Refresh)));
        }
        return menu
            .item(item("Restaurer", IconName::Undo2, Box::new(Restore)))
            .item(item("Aperçu en grand", IconName::Eye, Box::new(Look)))
            .separator()
            .item(item("Supprimer définitivement", IconName::X, Box::new(Erase)));
    }
    let can_paste = win::clipboard_get().is_some();
    if chosen.is_empty() {
        return menu
            .item(item("Nouveau dossier", IconName::FolderPlus, Box::new(NewFolder)))
            .item(item("Nouveau fichier", IconName::FilePlus, Box::new(NewFile)))
            .item(item("Coller", IconName::ClipboardPaste, Box::new(PasteFiles)).disabled(!can_paste))
            .separator()
            .item(item("Annuler la dernière action", IconName::Undo2, Box::new(Undo)))
            .separator()
            .item(item("Analyser l’espace", IconName::ChartPie, Box::new(MapView)))
            .item(item("Mesurer les dossiers", IconName::Ruler, Box::new(Measure)))
            .item(item("Chercher les doublons ici", IconName::Copy, Box::new(Duplicates)))
            .item(item("Faire le ménage", IconName::Sparkles, Box::new(Clean)))
            .item(item("Vider la corbeille", IconName::Trash, Box::new(EmptyBin)))
            .separator()
            .item(item("Copier le chemin", IconName::Link, Box::new(CopyPath)))
            .item(item("Épingler ou détacher", IconName::Pin, Box::new(Pin)))
            .item(item("Ouvrir un terminal ici", IconName::Terminal, Box::new(Terminal)))
            .item(item("Relire le dossier", IconName::RefreshCw, Box::new(Refresh)))
            .item(item("Propriétés", IconName::Info, Box::new(Properties)));
    }
    let folders = chosen.iter().any(|entry| entry.is_dir());
    let many = chosen.len() > 1;
    let archives = chosen.iter().all(|entry| entry.kind == Kind::Archive);
    let winrar = win::winrar().is_some();
    let menu = menu.item(item("Ouvrir", IconName::CornerDownLeft, Box::new(Open)));
    let menu = if folders {
        menu.item(item("Ouvrir dans un nouvel onglet", IconName::SquarePlus, Box::new(OpenInTab)))
    } else {
        menu.item(item("Aperçu en grand", IconName::Eye, Box::new(Look)))
    };
    let menu = menu.separator();
    let menu = if winrar && archives {
        menu.item(item("Extraire dans un dossier", IconName::FolderOpen, Box::new(Extract)))
    } else {
        menu
    };
    let menu =
        if winrar { menu.item(item("Compresser en ZIP", IconName::Package, Box::new(Zip))).separator() } else { menu };
    menu.item(item("Couper", IconName::Scissors, Box::new(CutFiles)))
        .item(item("Copier", IconName::Copy, Box::new(CopyFiles)))
        .item(item("Coller", IconName::ClipboardPaste, Box::new(PasteFiles)).disabled(!can_paste))
        .item(item("Copier le chemin", IconName::Link, Box::new(CopyPath)))
        .separator()
        .item(item(if many { "Renommer ensemble" } else { "Renommer" }, IconName::PencilLine, Box::new(Rename)))
        .item(item("Poser sur l’étagère", IconName::Library, Box::new(ToShelf)))
        .item(item("Épingler ou détacher", IconName::Pin, Box::new(Pin)).disabled(!folders || many))
        .separator()
        .item(item("Mettre à la corbeille", IconName::Trash, Box::new(Trash)))
        .item(item("Supprimer définitivement", IconName::X, Box::new(Erase)))
        .separator()
        .item(item("Propriétés", IconName::Info, Box::new(Properties)))
        .item(item("Menu de Windows", IconName::Ellipsis, Box::new(SystemMenu)))
}
