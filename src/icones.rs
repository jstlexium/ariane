//! Icônes pleines, une par sorte de fichier. Elles sont tracées à la taille affichée : réduire une
//! grande image les rendrait floues.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use ariane_core::entree::{Kind, extension};
use gpui_kit::*;

type Drawing = &'static [u8];

macro_rules! drawings {
    ($($name:ident $file:literal)*) => {
        $(pub const $name: Drawing = include_bytes!(concat!("../assets/icones/", $file, ".svg"));)*
    };
}

drawings! {
    FOLDER "dossier"
    IMAGE "image"
    VIDEO "video"
    AUDIO "audio"
    TEXT "texte"
    PDF "pdf"
    SHEET "tableau"
    SLIDES "diapos"
    CODE "code"
    ARCHIVE "archive"
    APP "app"
    OTHER "autre"
    DRIVE "disque"
}

fn drawing(kind: Kind, name: &str) -> Drawing {
    match kind {
        Kind::Folder => FOLDER,
        Kind::Image => IMAGE,
        Kind::Video => VIDEO,
        Kind::Audio => AUDIO,
        Kind::Code => CODE,
        Kind::Archive => ARCHIVE,
        Kind::App => APP,
        Kind::Other => OTHER,
        Kind::Document => match extension(name).to_ascii_lowercase().as_str() {
            "pdf" => PDF,
            "xls" | "xlsx" | "xlsm" | "ods" | "csv" | "tsv" => SHEET,
            "ppt" | "pptx" | "odp" => SLIDES,
            _ => TEXT,
        },
    }
}

/// L'icône d'un fichier ou d'un dossier, d'après sa nature et son nom.
pub fn file(kind: Kind, name: &str, side: f32, cx: &App) -> Img {
    draw(drawing(kind, name), side, cx)
}

pub fn draw(drawing: Drawing, side: f32, cx: &App) -> Img {
    thread_local!(static DRAWN: RefCell<HashMap<(usize, u32), Arc<RenderImage>>> = RefCell::default());
    // Deux points par pixel : net jusqu'à une échelle d'écran de 200 %.
    let points = (side * 2.) as u32;
    let image = DRAWN.with_borrow_mut(|drawn| {
        let image = drawn.entry((drawing.as_ptr() as usize, points)).or_insert_with(|| {
            let renderer = cx.svg_renderer();
            let svg = renderer.parse_svg(drawing).expect("icône illisible");
            let points = DevicePixels(points as i32);
            renderer.render_parsed(&svg, SvgSize::Size(size(points, points))).expect("icône vide")
        });
        image.clone()
    });
    img(image).size(px(side)).flex_none()
}
