//! Les doublons d'un dossier. Un exemplaire au moins reste toujours, et rien n'est effacé d'ici :
//! les copies choisies passent par la corbeille.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ariane_core::Stop;
use ariane_core::doublons::{self, Advance, Copy, Group};
use ariane_core::entree::{Kind, extension, human_date, human_size};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::{folder_name, open_path};
use crate::icones;
use crate::theme::palette;

enum Row {
    Head(usize),
    File(usize, usize),
}

pub struct Duplicates {
    root: PathBuf,
    /// `None` pendant la recherche.
    groups: Option<Vec<Group>>,
    rows: Vec<Row>,
    /// Copies à mettre à la corbeille.
    extra: HashSet<PathBuf>,
    advance: Arc<Mutex<Advance>>,
    stop: Stop,
    scroll: UniformListScrollHandle,
}

/// Les fichiers à mettre à la corbeille.
impl EventEmitter<Vec<PathBuf>> for Duplicates {}

impl Drop for Duplicates {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Duplicates {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let (stop, advance) = (Stop::default(), Arc::<Mutex<Advance>>::default());
        let (send, receive) = async_channel::bounded(1);
        std::thread::spawn({
            let (root, stop, advance) = (root.clone(), stop.clone(), advance.clone());
            move || {
                if let Some(groups) = doublons::find(&root, &stop, &advance) {
                    let _ = send.send_blocking(groups);
                }
            }
        });
        cx.spawn(async move |this, cx| {
            loop {
                let groups = match receive.try_recv() {
                    Ok(groups) => Some(groups),
                    Err(async_channel::TryRecvError::Empty) => None,
                    Err(_) => return,
                };
                let over = groups.is_some();
                let alive = this.update(cx, |this, cx| {
                    if let Some(groups) = groups {
                        this.found(groups);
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
        Duplicates {
            root,
            groups: None,
            rows: Vec::new(),
            extra: HashSet::new(),
            advance,
            stop,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn found(&mut self, groups: Vec<Group>) {
        for (g, group) in groups.iter().enumerate() {
            self.rows.push(Row::Head(g));
            self.rows.extend((0..group.files.len()).map(|f| Row::File(g, f)));
            // Le premier est gardé : c'est le plus souvent l'original.
            self.extra.extend(group.files.iter().skip(1).map(|copy| copy.path.clone()));
        }
        self.groups = Some(groups);
    }

    fn toggle(&mut self, group: usize, path: &Path, cx: &mut Context<Self>) {
        let Some(files) = self.groups.as_ref().and_then(|groups| groups.get(group)).map(|group| &group.files) else {
            return;
        };
        if !self.extra.remove(path) && can_drop(files, &self.extra) {
            self.extra.insert(path.into());
        }
        cx.notify();
    }

    fn drop_extra(&mut self, cx: &mut Context<Self>) {
        let groups = self.groups.as_deref().unwrap_or_default();
        cx.emit(groups.iter().flat_map(|group| still_extra(group, &self.extra)).collect());
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let groups = self.groups.as_ref()?;
        Some(match self.rows.get(at)? {
            Row::Head(g) => {
                let group = &groups[*g];
                let name = folder_name(&group.files[0].path);
                let kind = Kind::of_extension(extension(&name));
                div()
                    .h(px(34.))
                    .w_full()
                    .px_4()
                    .pt_2()
                    .gap_2()
                    .flex()
                    .items_center()
                    .child(icones::file(kind, &name, 20., cx))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().flex_none().text_color(p.ink2).child(format!(
                        "{} exemplaires de {}",
                        group.files.len(),
                        human_size(group.size)
                    )))
                    .into_any_element()
            }
            Row::File(g, f) => {
                let (group, copy) = (*g, &groups[*g].files[*f]);
                let extra = self.extra.contains(&copy.path);
                let (path, open) = (copy.path.clone(), copy.path.clone());
                let shown = copy.path.strip_prefix(&self.root).unwrap_or(&copy.path).to_string_lossy().into_owned();
                div()
                    .id(("copie", at))
                    .h(px(34.))
                    .w_full()
                    .pl_8()
                    .pr_4()
                    .gap_3()
                    .flex()
                    .items_center()
                    .hover(|style| style.bg(p.hover))
                    .child(Checkbox::new(("choix", at)).checked(extra).on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle(group, &path, cx);
                    })))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if extra { p.ink3 } else { p.ink })
                            .when(extra, |name| name.line_through())
                            .child(shown),
                    )
                    .child(div().flex_none().text_color(p.ink3).child(if extra { "À la corbeille" } else { "Gardé" }))
                    .child(
                        div()
                            .w(px(120.))
                            .flex_none()
                            .text_right()
                            .text_color(p.ink2)
                            .child(copy.modified.map(human_date).unwrap_or_default()),
                    )
                    .on_click(move |event, _, cx| {
                        if event.click_count() == 2 {
                            open_path(open.clone(), cx);
                        }
                    })
                    .into_any_element()
            }
        })
    }
}

/// Reste-t-il un exemplaire gardé si l'on en retire un de plus ?
fn can_drop(files: &[Copy], extra: &HashSet<PathBuf>) -> bool {
    files.iter().filter(|copy| !extra.contains(&copy.path)).count() > 1
}

/// Copies encore identiques à ce qui a été comparé. Aucune si plus rien d'intact n'est gardé.
fn still_extra(group: &Group, extra: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let intact = |copy: &&Copy| {
        copy.path.metadata().is_ok_and(|meta| meta.len() == group.size && meta.modified().ok() == copy.modified)
    };
    let (extra, kept): (Vec<&Copy>, Vec<&Copy>) =
        group.files.iter().filter(intact).partition(|copy| extra.contains(&copy.path));
    if kept.is_empty() { Vec::new() } else { extra.into_iter().map(|copy| copy.path.clone()).collect() }
}

impl Render for Duplicates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let title = format!("Doublons dans « {} »", folder_name(&self.root));
        let base = div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .text_color(p.ink)
            .child(div().px_4().pt_4().pb_3().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title));
        let middle = || div().flex_1().flex().flex_col().items_center().justify_center().gap_3().text_color(p.ink2);
        let Some(groups) = &self.groups else {
            let Advance { seen, compared, to_compare } = *self.advance.lock().unwrap();
            let text = match to_compare {
                0 => format!("{seen} fichiers vus"),
                _ => format!("{compared} fichiers comparés sur {to_compare}"),
            };
            return base.child(middle().child(Spinner::new().color(p.fil)).child(text));
        };
        if groups.is_empty() {
            return base.child(middle().child("Aucun doublon ici."));
        }
        let freed: u64 = groups
            .iter()
            .map(|group| group.size * group.files.iter().filter(|copy| self.extra.contains(&copy.path)).count() as u64)
            .sum();
        let count = self.extra.len();
        base.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "doublons",
                        self.rows.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .child(Scrollbar::vertical(&self.scroll)),
        )
        .child(
            div()
                .p_3()
                .pl_4()
                .gap_3()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(p.line)
                .child(div().flex_1().text_color(p.ink2).child(format!(
                    "{} gaspillés en tout. Un exemplaire au moins est toujours gardé.",
                    human_size(groups.iter().map(Group::wasted).sum())
                )))
                .child(
                    Button::new("corbeille")
                        .primary()
                        .disabled(count == 0)
                        .label(match count {
                            1 => format!("Mettre 1 copie à la corbeille ({})", human_size(freed)),
                            n => format!("Mettre {n} copies à la corbeille ({})", human_size(freed)),
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.drop_extra(cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` apporte aussi un `test`, qui masquerait celui de Rust.
    use core::prelude::v1::test;

    #[test]
    fn one_intact_copy_is_always_kept() {
        let dir = std::env::temp_dir().join(format!("ariane-doublons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<Copy> = ["a", "b", "c"]
            .iter()
            .map(|name| {
                let path = dir.join(name);
                std::fs::write(&path, "pareil").unwrap();
                Copy { modified: path.metadata().unwrap().modified().ok(), created: None, path }
            })
            .collect();
        let extra: HashSet<PathBuf> = files[1..].iter().map(|copy| copy.path.clone()).collect();
        assert!(!can_drop(&files, &extra));
        let group = Group { size: 6, files };
        assert_eq!(still_extra(&group, &extra).len(), 2);
        // Une copie modifiée depuis n'est plus un doublon.
        std::fs::write(&group.files[2].path, "différent").unwrap();
        assert_eq!(still_extra(&group, &extra), [group.files[1].path.clone()]);
        // L'exemplaire gardé a disparu : on ne touche plus à rien.
        std::fs::remove_file(&group.files[0].path).unwrap();
        assert!(still_extra(&group, &extra).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
