//! La fenêtre : volets, onglets, barre latérale, étagère, et tout ce qui passe d'un dossier à l'autre.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use ariane_core::entree::{Kind, human_date, human_size};
use ariane_core::fil::{self, Fil, Knot};
use ariane_core::menage::Places;
use ariane_core::ops::{self, Clash, Job};
use ariane_core::{archives, win};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Icon, Sizable as _, TitleBar, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::browser::{Browser, Event, Place, SizeCache, folder_name};
use crate::cleanup::{Asked, Cleanup};
use crate::duplicates::Duplicates as DuplicatesView;
use crate::icones;
use crate::palette::{Chosen, Palette as PaletteView};
use crate::premiers_pas::{Done, FirstSteps};
use crate::preview::Preview as PreviewView;
use crate::reglages::{Settings, View};
use crate::rename::RenameMany;
use crate::theme::{Mode, gauge, kind_color, palette};
use crate::transfers::{Finished, Transfers};
use crate::views::{Dragged, icon_button, knot, segment, segments};
use crate::*;

const FIL: &str = "fil.json";
const SIDE: Pixels = px(216.);
const PANEL: Pixels = px(312.);
const BAR: Pixels = px(46.);

struct Pane {
    tabs: Vec<Entity<Browser>>,
    active: usize,
}

/// Temps pendant lequel l'action finie reste proposée en bas.
const OFFER: std::time::Duration = std::time::Duration::from_secs(10);

/// Ce qui s'affiche par-dessus la fenêtre.
enum Over {
    Palette(Entity<PaletteView>),
    Look,
    Rename(Entity<RenameMany>),
    Duplicates(Entity<DuplicatesView>),
    Cleanup(Entity<Cleanup>),
    FirstSteps(Entity<FirstSteps>),
}

pub struct Shell {
    panes: Vec<Pane>,
    pane: usize,
    closed: Vec<Place>,
    fil: Fil,
    /// Le nœud proposé en bas de la fenêtre, et le délai qui le retire.
    offer: Option<(u64, Task<()>)>,
    /// Le panneau de droite montre l'historique plutôt que l'aperçu.
    history: bool,
    preview: Entity<PreviewView>,
    transfers: Entity<Transfers>,
    shelf: Vec<PathBuf>,
    over: Option<Over>,
    /// Élément tout juste créé, à nommer dès qu'il apparaît.
    naming: Option<PathBuf>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

type Answer = Rc<dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)>;

impl Shell {
    pub fn new(asked: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        theme::backdrop(window, cx);
        let transfers = cx.new(|_| Transfers::default());
        let subscriptions = vec![
            cx.subscribe_in(&transfers, window, Self::on_finished),
            cx.observe(&transfers, |_, _, cx| cx.notify()),
            cx.observe_window_appearance(window, |_, window, cx| {
                theme::apply(cx);
                theme::backdrop(window, cx);
                window.refresh();
            }),
        ];
        let mut shell = Shell {
            panes: Vec::new(),
            pane: 0,
            closed: Vec::new(),
            fil: fil::load(FIL),
            offer: None,
            history: false,
            preview: cx.new(|_| PreviewView::new()),
            transfers,
            shelf: Vec::new(),
            over: None,
            naming: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        let mut wanted: Vec<Vec<PathBuf>> = Settings::get(cx).tabs.clone();
        if !asked.is_empty() {
            wanted = vec![asked];
        }
        wanted.retain(|tabs| !tabs.is_empty());
        if wanted.is_empty() {
            wanted.push(vec![PathBuf::new()]);
        }
        for tabs in wanted.into_iter().take(2) {
            shell.panes.push(Pane { tabs: Vec::new(), active: 0 });
            shell.pane = shell.panes.len() - 1;
            tabs.into_iter().for_each(|path| shell.show(path, window, cx));
        }
        shell.pane = 0;
        shell.browser().read(cx).focus.clone().focus(window, cx);
        if !Settings::get(cx).welcomed {
            shell.first_steps(window, cx);
        }
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.may_close(window, cx)).unwrap_or(true)
        });
        shell
    }

    fn browser(&self) -> Entity<Browser> {
        let pane = &self.panes[self.pane];
        pane.tabs[pane.active].clone()
    }

    fn browsers(&self) -> Vec<Entity<Browser>> {
        self.panes.iter().flat_map(|pane| pane.tabs.iter().cloned()).collect()
    }

    fn here(&self, cx: &App) -> Option<PathBuf> {
        self.browser().read(cx).folder().map(Path::to_path_buf)
    }

    fn chosen(&self, cx: &App) -> Vec<PathBuf> {
        self.browser().read(cx).chosen_paths()
    }

    // ---- Onglets et volets ----

    /// Ouvre un onglet sur un dossier, ou sur le dossier d'un fichier en le montrant.
    fn show(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let place = if path.as_os_str().is_empty() {
            Place::Home
        } else if path.is_file() {
            let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
            self.open_tab(Place::Folder(parent), window, cx);
            return self.browser().update(cx, |browser, _| browser.reveal(vec![path]));
        } else if path.is_dir() {
            Place::Folder(path)
        } else {
            Place::Home
        };
        self.open_tab(place, window, cx);
    }

    fn open_tab(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let browser = cx.new(|cx| Browser::new(place, window, cx));
        cx.subscribe_in(&browser, window, Self::on_browser).detach();
        let pane = &mut self.panes[self.pane];
        let at = if pane.tabs.is_empty() { 0 } else { pane.active + 1 };
        pane.tabs.insert(at, browser);
        self.activate(self.pane, at, window, cx);
    }

    /// Un seul onglet de paramètres : le rouvrir le montre.
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_over(window, cx);
        let open =
            self.panes.iter().enumerate().find_map(|(at, pane)| {
                Some((at, pane.tabs.iter().position(|tab| tab.read(cx).place == Place::Settings)?))
            });
        match open {
            Some((pane, tab)) => self.activate(pane, tab, window, cx),
            None => self.open_tab(Place::Settings, window, cx),
        }
    }

    fn activate(&mut self, pane: usize, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.pane = pane;
        self.panes[pane].active = tab;
        self.browser().read(cx).focus.clone().focus(window, cx);
        self.remember_tabs(cx);
        self.update_preview(window, cx);
        cx.notify();
    }

    fn close_tab(&mut self, pane: usize, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.panes[pane].tabs.remove(tab).read(cx).place.clone();
        self.closed.push(place);
        if self.panes[pane].tabs.is_empty() {
            if self.panes.len() == 1 {
                self.open_tab(Place::Home, window, cx);
            } else {
                self.panes.remove(pane);
                self.pane = 0;
                return self.activate(0, self.panes[0].active, window, cx);
            }
        }
        let pane = pane.min(self.panes.len() - 1);
        let Pane { tabs, active } = &self.panes[pane];
        let next = if tab < *active { active - 1 } else { (*active).min(tabs.len() - 1) };
        self.activate(pane, next, window, cx);
    }

    fn step_tab(&mut self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &self.panes[self.pane];
        let next = (pane.active + pane.tabs.len() + by - 1) % pane.tabs.len();
        self.activate(self.pane, next, window, cx);
    }

    fn split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.len() == 1 {
            let place = self.browser().read(cx).place.clone();
            self.panes.push(Pane { tabs: Vec::new(), active: 0 });
            self.pane = 1;
            self.open_tab(place, window, cx);
        } else {
            // Les onglets du second volet rejoignent le premier.
            let active = self.browser();
            let other = self.panes.pop().unwrap();
            self.panes[0].tabs.extend(other.tabs);
            let at = self.panes[0].tabs.iter().position(|tab| *tab == active).unwrap_or(0);
            self.activate(0, at, window, cx);
        }
    }

    fn remember_tabs(&self, cx: &mut Context<Self>) {
        let tabs = self
            .panes
            .iter()
            .map(|pane| {
                let tabs = pane.tabs.iter().map(|tab| tab.read(cx)).filter(|tab| tab.place != Place::Settings);
                // Une archive ouverte est effacée un jour ou l'autre : on garde le dossier où elle est rangée.
                let kept = |dir| archives::steps(dir).find(|step| !archives::inside(step)).unwrap_or_default();
                tabs.map(|tab| tab.folder().map(kept).unwrap_or_default()).collect()
            })
            .collect();
        Settings::change(cx, |settings| settings.tabs = tabs);
    }

    fn go(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.browser().update(cx, |browser, cx| {
            browser.go(Place::Folder(path), window, cx);
            browser.focus.focus(window, cx);
        });
    }

    fn on_browser(&mut self, browser: &Entity<Browser>, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Moved => {
                self.remember_tabs(cx);
                if let Some(path) = browser.read(cx).folder().filter(|p| !archives::inside(p)).map(Path::to_path_buf) {
                    let places = cx.global_mut::<Lieux>();
                    places.visits.add(&path, ops::now());
                    let _ = fil::save(VISITS, &places.visits);
                }
                self.update_preview(window, cx);
                cx.notify();
            }
            Event::Selection => {
                let created = self.naming.take_if(|path| browser.read(cx).selected.contains(path)).is_some();
                if created {
                    browser.update(cx, |browser, cx| browser.rename(window, cx));
                }
                if *browser == self.browser() {
                    self.update_preview(window, cx);
                }
            }
            Event::Focused => {
                if let Some(pane) = self.panes.iter().position(|pane| pane.tabs.contains(browser))
                    && pane != self.pane
                {
                    self.pane = pane;
                    self.update_preview(window, cx);
                    cx.notify();
                }
            }
            Event::Run(job) => self.run(job.clone(), cx),
            Event::Drop { paths, dest, copy } => {
                // Comme Windows : déplacer sur le même disque, copier vers un autre.
                let disk = |path: &Path| path.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
                let copy = copy.unwrap_or_else(|| paths.first().is_some_and(|path| disk(path) != disk(dest)));
                self.transfer(paths.clone(), dest.clone(), copy, window, cx);
            }
            Event::Look => self.look(window, cx),
            Event::OpenTab(path) => self.open_tab(Place::Folder(path.clone()), window, cx),
            Event::RenameMany(paths) => self.rename_many(paths.clone(), window, cx),
            Event::Failed(text) => window.push_notification(Notification::error(text.clone()), cx),
        }
    }

    // ---- Agir sur le disque ----

    fn run(&mut self, job: Job, cx: &mut Context<Self>) {
        self.start(job, None, cx);
    }

    fn start(&mut self, job: Job, knot: Option<u64>, cx: &mut Context<Self>) {
        let leaving = job.leaving();
        for browser in self.browsers() {
            browser.update(cx, |browser, _| browser.release(&leaving));
        }
        self.transfers.update(cx, |transfers, cx| transfers.add(job, knot, cx));
    }

    fn on_finished(&mut self, _: &Entity<Transfers>, done: &Finished, window: &mut Window, cx: &mut Context<Self>) {
        let Finished { job, knot, report } = done;
        let mut changed = job.leaving();
        changed.extend(report.steps.iter().flat_map(|step| step.paths()));
        cx.global_mut::<SizeCache>().forget(&changed);
        // Une autre fenêtre d'Ariane a pu ajouter ses actions au même fil.
        self.fil = fil::load(FIL);
        let touched = match knot {
            Some(id) => {
                self.fil.flip(*id, report);
                Some(*id)
            }
            // Une suppression définitive laisse une trace, même sans retour possible.
            None if !report.steps.is_empty()
                || (matches!(job, Job::Erase(_) | Job::Purge(_)) && report.errors.is_empty()) =>
            {
                Some(self.fil.record(job.label(), ops::now(), report.steps.clone()))
            }
            None => None,
        };
        if let Some(id) = touched {
            let hide = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(OFFER).await;
                let _ = this.update(cx, |this, cx| this.drop_offer(cx));
            });
            self.offer = Some((id, hide));
        }
        if let Job::Unpack(archive) = job
            && report.errors.is_empty()
            && !report.stopped
            && let Ok(place) = archives::place(archive)
        {
            self.go(place, window, cx);
        }
        if let Err(error) = fil::save(FIL, &self.fil) {
            window.push_notification(Notification::error(format!("Le fil n’a pas pu être enregistré : {error}")), cx);
        }
        self.shelf.retain(|path| path.symlink_metadata().is_ok());
        // Ce qui vient d'arriver est montré dans le volet actif.
        let arrived: Vec<PathBuf> =
            report.steps.iter().filter_map(|step| step.arrival().map(Path::to_path_buf)).collect();
        if matches!(job, Job::NewFolder(_) | Job::NewFile(_)) {
            self.naming = arrived.first().cloned();
        }
        if !arrived.is_empty() {
            self.browser().update(cx, |browser, _| browser.reveal(arrived));
        }
        for browser in self.browsers() {
            browser.update(cx, |browser, cx| browser.settle(&changed, window, cx));
        }
        if !report.errors.is_empty() {
            window.push_notification(Notification::error(errors_in_words(&report.errors)).autohide(false), cx);
        }
        cx.notify();
    }

    /// Copie ou déplace, après avoir demandé quoi faire des noms déjà pris.
    fn transfer(
        &mut self,
        mut paths: Vec<PathBuf>,
        dest: PathBuf,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // D'une archive ouverte on ne sort que des copies.
        let copy = copy || paths.iter().any(|path| archives::inside(path));
        if !copy {
            paths.retain(|path| path.parent() != Some(&dest));
        }
        if paths.is_empty() {
            return;
        }
        let job = move |clash| {
            let (sources, dest) = (paths.clone(), dest.clone());
            if copy { Job::Copy { sources, dest, clash } } else { Job::Move { sources, dest, clash } }
        };
        let (Job::Copy { sources, dest, .. } | Job::Move { sources, dest, .. }) = job(Clash::KeepBoth) else { return };
        let taken = ops::clashes(&sources, &dest);
        if taken.is_empty() {
            // Un nom pris entre-temps ne fera rien perdre.
            return self.run(job(Clash::KeepBoth), cx);
        }
        let title = match taken.as_slice() {
            [one] => format!("« {} » existe déjà dans « {} »", folder_name(one), folder_name(&dest)),
            many => format!("{} noms sont déjà pris dans « {} »", many.len(), folder_name(&dest)),
        };
        let mut text: Vec<String> = Vec::new();
        if taken.len() > 1 {
            text.extend(taken.iter().take(6).map(|path| folder_name(path)));
            text.extend((taken.len() > 6).then(|| format!("et {} de plus", taken.len() - 6)));
        }
        let old =
            if win::has_bin(&dest) { "met l’ancien à la corbeille" } else { "efface l’ancien pour toujours" };
        text.push(format!("Remplacer {old} et fusionne les dossiers."));
        let answer = |label: &'static str, clash| {
            let job = job.clone();
            let run: Answer = Rc::new(move |this, _, cx| this.run(job(clash), cx));
            (label, run)
        };
        let answers = vec![
            answer("Ignorer", Clash::Skip),
            answer("Remplacer", Clash::Replace),
            answer("Garder les deux", Clash::KeepBoth),
        ];
        self.ask(title, text, answers, false, window, cx);
    }

    /// Pose une question. La dernière réponse est mise en avant : Entrée la donne, Échap annule.
    fn ask(
        &mut self,
        title: String,
        text: Vec<String>,
        answers: Vec<(&'static str, Answer)>,
        danger: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let ready = cx.focus_handle();
        let default = ready.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let p = palette(cx);
            let last = answers.len() - 1;
            let buttons = answers.iter().enumerate().map(|(i, (label, answer))| {
                let (this, answer) = (this.clone(), answer.clone());
                Button::new(("reponse", i))
                    .label(*label)
                    .when(i == last, |button| button.track_focus(&default))
                    .when(i == last && danger, |button| button.danger())
                    .when(i == last && !danger, |button| button.primary())
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let _ = this.update(cx, |this, cx| answer(this, window, cx));
                    })
            });
            let cancel =
                Button::new("annuler").ghost().label("Annuler").on_click(|_, window, cx| window.close_dialog(cx));
            dialog
                .w(px(500.))
                .bg(p.raised)
                .title(title.clone())
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.ink2)
                        .children(text.iter().map(|line| div().py(px(2.)).child(line.clone()))),
                )
                .footer(DialogFooter::new().child(cancel).children(buttons))
        });
        ready.focus(window, cx);
    }

    fn trash(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        // Un seul élément sans corbeille ne doit pas faire effacer les autres pour toujours.
        let (kept, lost): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| win::has_bin(path));
        if !kept.is_empty() {
            self.run(Job::Trash(kept), cx);
        }
        self.erase(lost, "Ce disque n’a pas de corbeille.", window, cx);
    }

    fn erase(&mut self, paths: Vec<PathBuf>, why: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_erase(&paths, why, Job::Erase(paths.clone()), window, cx);
    }

    /// Dans la corbeille, supprimer est toujours définitif. Rend faux ailleurs.
    fn purge(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let browser = self.browser();
        if browser.read(cx).place != Place::Bin {
            return false;
        }
        let items = browser.read(cx).chosen_in_bin();
        let origins: Vec<PathBuf> = items.iter().map(|(_, origin)| origin.clone()).collect();
        self.ask_erase(&origins, "", Job::Purge(items), window, cx);
        true
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.browser().read(cx).chosen_in_bin();
        if items.is_empty() {
            return window.push_notification(Notification::info("Choisis d’abord des éléments dans la corbeille."), cx);
        }
        self.run(Job::Restore(items), cx);
    }

    fn ask_erase(&mut self, names: &[PathBuf], why: &str, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        if names.is_empty() {
            return;
        }
        let title = match names {
            [one] => format!("Supprimer « {} » pour toujours ?", folder_name(one)),
            many => format!("Supprimer {} éléments pour toujours ?", many.len()),
        };
        let text = format!("{why} Le fil ne pourra pas revenir en arrière.");
        let run: Answer = Rc::new(move |this, _, cx| this.run(job.clone(), cx));
        self.ask(title, vec![text.trim().into()], vec![("Supprimer", run)], true, window, cx);
    }

    /// Défait un nœud, ou le rétablit s'il était défait.
    fn flip(&mut self, knot: Option<Knot>, window: &mut Window, cx: &mut Context<Self>) {
        self.fil = fil::load(FIL);
        match knot {
            // Deux annulations à la fois se marcheraient dessus.
            Some(_) if self.transfers.read(cx).undoing() => {}
            Some(knot) if self.fil.get(knot.id) != Some(&knot) => {
                window.push_notification(Notification::info("Le fil a changé dans une autre fenêtre."), cx);
                cx.notify();
            }
            Some(knot) => {
                let label = format!("{} : {}", if knot.undone { "Rétablir" } else { "Annuler" }, knot.label);
                self.start(Job::Undo { label, steps: knot.steps }, Some(knot.id), cx);
            }
            None => window.push_notification(Notification::info("Rien à changer de ce côté du fil."), cx),
        }
    }

    fn create(&mut self, file: bool, cx: &mut Context<Self>) {
        let Some(dir) = self.here(cx) else { return };
        let path = ops::free_name(&dir.join(if file { "Nouveau fichier.txt" } else { "Nouveau dossier" }));
        self.run(if file { Job::NewFile(path) } else { Job::NewFolder(path) }, cx);
    }

    fn put(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.chosen(cx);
        let cut = cut && !paths.iter().any(|path| archives::inside(path));
        if !paths.is_empty()
            && let Err(error) = win::clipboard_put(&paths, cut)
        {
            window.push_notification(Notification::error(format!("Le presse-papiers est occupé : {error}")), cx);
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(dest), Some((paths, cut))) = (self.here(cx), win::clipboard_get()) else { return };
        self.transfer(paths, dest, !cut, window, cx);
        if cut {
            // Un fichier coupé ne se colle qu'une fois.
            win::clipboard_clear();
        }
    }

    fn to_other_pane(&mut self, copy: bool, window: &mut Window, cx: &mut Context<Self>) {
        let other = self.panes.get(1 - self.pane.min(1)).map(|pane| pane.tabs[pane.active].clone());
        let dest = other.and_then(|other| other.read(cx).folder().map(Path::to_path_buf));
        match dest {
            Some(dest) => self.transfer(self.chosen(cx), dest, copy, window, cx),
            None => window.push_notification(Notification::info("Ouvre un dossier dans un second volet avec F3."), cx),
        }
    }

    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.transfers.read(cx).busy() {
            return true;
        }
        let quit: Answer = Rc::new(|this, _, cx| {
            this.transfers.update(cx, |transfers, _| transfers.stop_all());
            // Le temps que le fichier en cours soit nettoyé.
            let transfers = this.transfers.clone();
            cx.spawn(async move |_, cx| {
                while transfers.read_with(cx, |transfers, _| transfers.busy()) {
                    cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let text = "Ce qui est déjà arrivé restera à sa place, et le fil permettra de l’annuler.".to_string();
        self.ask("Un transfert est en cours".into(), vec![text], vec![("Arrêter et quitter", quit)], true, window, cx);
        false
    }

    // ---- Par-dessus la fenêtre ----

    fn first_steps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_over(window, cx);
        let view = cx.new(|_| FirstSteps::default());
        cx.subscribe_in(&view, window, |this, _, done: &Done, window, cx| {
            this.close_over(window, cx);
            if done.space {
                this.browser().update(cx, |browser, cx| browser.show_space(window, cx));
            }
        })
        .detach();
        self.focus.focus(window, cx);
        self.over = Some(Over::FirstSteps(view));
        cx.notify();
    }

    fn close_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.over.take(), Some(Over::FirstSteps(_))) && !Settings::get(cx).welcomed {
            Settings::change(cx, |settings| settings.welcomed = true);
        }
        self.preview.update(cx, |preview, _| preview.large = false);
        self.browser().read(cx).focus.clone().focus(window, cx);
        cx.notify();
    }

    fn open_palette(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_over(window, cx);
        let browser = self.browser();
        let here: Vec<_> = {
            let browser = browser.read(cx);
            let entries = (0..browser.shown.len()).filter_map(|at| browser.at(at));
            entries.filter(|entry| entry.origin.is_none()).cloned().collect()
        };
        let view = cx.new(|cx| PaletteView::new(text, &here, window, cx));
        cx.subscribe_in(&view, window, |this, _, chosen, window, cx| {
            this.close_over(window, cx);
            match chosen {
                Chosen::Go(path) => this.go(path.clone(), window, cx),
                Chosen::Show(path) => {
                    let Some(parent) = path.parent() else { return };
                    let browser = this.browser();
                    if browser.read(cx).folder() == Some(parent) {
                        browser.update(cx, |browser, cx| browser.select_paths(std::slice::from_ref(path), cx));
                    } else {
                        this.go(parent.into(), window, cx);
                        browser.update(cx, |browser, _| browser.reveal(vec![path.clone()]));
                    }
                }
                Chosen::Do(action) => window.dispatch_action(action.boxed_clone(), cx),
                Chosen::Nothing => {}
            }
        })
        .detach();
        self.over = Some(Over::Palette(view));
        cx.notify();
    }

    fn rename_many(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| RenameMany::new(paths, window, cx));
        cx.subscribe_in(&view, window, |this, _, moves: &Vec<(PathBuf, PathBuf)>, window, cx| {
            this.close_over(window, cx);
            if !moves.is_empty() {
                this.run(Job::Rename(moves.clone()), cx);
            }
        })
        .detach();
        self.over = Some(Over::Rename(view));
        cx.notify();
    }

    fn find_duplicates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.here(cx) else { return };
        let view = cx.new(|cx| DuplicatesView::new(dir, cx));
        cx.subscribe_in(&view, window, |this, _, paths: &Vec<PathBuf>, window, cx| {
            this.close_over(window, cx);
            this.trash(paths.clone(), window, cx);
        })
        .detach();
        self.focus.focus(window, cx);
        self.over = Some(Over::Duplicates(view));
        cx.notify();
    }

    fn clean(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let places = Places::of_this_pc(self.here(cx).as_deref());
        let view = cx.new(|cx| Cleanup::new(places, cx));
        cx.subscribe_in(&view, window, |this, _, asked: &Asked, window, cx| {
            this.close_over(window, cx);
            match asked {
                Asked::Trash(paths) => this.trash(paths.clone(), window, cx),
                Asked::EmptyBin => this.empty_bin(window, cx),
                Asked::Show(path) => {
                    let Some(parent) = path.parent().map(Path::to_path_buf) else { return };
                    this.show(parent, window, cx);
                    this.browser().update(cx, |browser, _| browser.reveal(vec![path.clone()]));
                }
            }
        })
        .detach();
        self.focus.focus(window, cx);
        self.over = Some(Over::Cleanup(view));
        cx.notify();
    }

    /// Vider la corbeille efface pour de bon : toujours demandé.
    fn empty_bin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (size, count) = win::bin_size();
        if count == 0 {
            return window.push_notification(Notification::info("La corbeille est déjà vide."), cx);
        }
        let text = format!(
            "{count} éléments, {}, effacés pour toujours. Le fil ne pourra plus rendre ce qui y a été mis.",
            human_size(size)
        );
        let run: Answer = Rc::new(|_, window, cx| {
            cx.spawn_in(window, async move |this, cx| {
                let done = cx.background_spawn(async { win::empty_bin() }).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    for browser in this.browsers() {
                        browser.update(cx, |browser, cx| browser.settle(&[], window, cx));
                    }
                    let note = match done {
                        Ok(()) => Notification::success("La corbeille est vide."),
                        Err(error) => Notification::error(format!("La corbeille n’a pas pu être vidée : {error}")),
                    };
                    window.push_notification(note, cx);
                });
            })
            .detach();
        });
        self.ask("Vider la corbeille ?".into(), vec![text], vec![("Vider la corbeille", run)], true, window, cx);
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.over, Some(Over::Look)) {
            return self.close_over(window, cx);
        }
        if self.over.is_none() && !self.browser().read(cx).chosen().is_empty() {
            self.over = Some(Over::Look);
            self.preview.update(cx, |preview, _| preview.large = true);
            self.update_preview(window, cx);
            cx.notify();
        }
    }

    fn update_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = Settings::get(cx).panel && !self.history || matches!(self.over, Some(Over::Look));
        if !shown || self.panes[self.pane].tabs.is_empty() {
            return;
        }
        let browser = self.browser();
        let browser = browser.read(cx);
        let mut entries: Vec<_> = browser.chosen().into_iter().cloned().collect();
        let chosen = !entries.is_empty();
        if !chosen {
            entries = (0..browser.shown.len()).filter_map(|at| browser.at(at)).cloned().collect();
        }
        let nowhere = if browser.place == Place::Bin { "Corbeille" } else { "" };
        let folder = browser.folder().unwrap_or(Path::new(nowhere)).to_path_buf();
        self.preview.update(cx, |preview, cx| preview.show(&folder, entries, chosen, window, cx));
    }

    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let browser = self.browser();
        let chosen = browser.read(cx).chosen();
        let chosen = chosen.first().filter(|e| e.is_dir() && e.origin.is_none()).map(|e| e.path.clone());
        let Some(path) = chosen.or_else(|| self.here(cx)) else { return };
        Settings::change(cx, |settings| match settings.pins.iter().position(|pin| *pin == path) {
            Some(at) => drop(settings.pins.remove(at)),
            None => settings.pins.push(path),
        });
        cx.notify();
    }

    fn change_settings(&mut self, edit: impl FnOnce(&mut Settings), window: &mut Window, cx: &mut Context<Self>) {
        Settings::change(cx, edit);
        theme::apply(cx);
        theme::backdrop(window, cx);
        for browser in self.browsers() {
            browser.update(cx, |browser, cx| {
                browser.show_planets(Settings::get(cx).shows_planets());
                browser.load(cx);
            });
        }
        self.update_preview(window, cx);
        window.refresh();
    }

    fn drag_left(&mut self, event: &DragMoveEvent<Dragged>, window: &mut Window, cx: &mut Context<Self>) {
        let inside = Bounds { origin: Point::default(), size: window.viewport_size() };
        if inside.contains(&event.event.position) {
            return;
        }
        // Sorti de la fenêtre : Windows prend le relais, vers n'importe quelle application.
        let paths = event.drag(cx).paths();
        cx.stop_active_drag(window);
        for browser in self.browsers() {
            browser.update(cx, |browser, _| browser.release(&paths));
        }
        let (send, receive) = async_channel::bounded(1);
        win::drag_out(paths, win::current_thread(), move || {
            let _ = send.send_blocking(());
        });
        cx.spawn_in(window, async move |this, cx| {
            let _ = receive.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                for browser in this.browsers() {
                    browser.update(cx, |browser, cx| browser.settle(&[], window, cx));
                }
            });
        })
        .detach();
    }

    // ---- Dessiner ----

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.has_panel(cx);
        let middle = window.viewport_size().width - SIDE - if panel { PANEL } else { px(0.) };
        let two = self.panes.len() == 2;
        let strips = self.panes.iter().enumerate().map(|(at, _)| {
            self.tab_strip(at, cx)
                .when(two && at == 0, |strip| strip.w(middle / 2.).flex_none())
                .when(!two || at == 1, |strip| strip.flex_1())
        });
        let strips: Vec<_> = strips.collect();
        let browser = self.browser();
        let (view, space) = (browser.read(cx).view, browser.read(cx).in_space());
        let settings = browser.read(cx).place == Place::Settings;
        let home = settings || browser.read(cx).place == Place::Home;
        let views = [
            ("Liste", View::List, IconName::List, "Liste (Ctrl+1)"),
            ("Grille", View::Grid, IconName::LayoutGrid, "Grille (Ctrl+2)"),
            ("Colonnes", View::Columns, IconName::Columns3, "Colonnes (Ctrl+3)"),
            ("Espace", View::Map, IconName::ChartPie, "Ce qui prend la place (Ctrl+4)"),
        ];
        let views = views.into_iter().map(|(id, one, icon, hint)| {
            // Seule la vue Espace est nommée : les trois autres sont des dessins connus de tous.
            segment(id, icon, (one == View::Map).then_some(id), !home && view == one, palette(cx))
                .tooltip(move |window, cx| component::tooltip::Tooltip::new(hint).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.browser().update(cx, |browser, cx| match one {
                        View::Map => browser.show_space(window, cx),
                        _ => browser.set_view(one, cx),
                    });
                }))
        });
        let views: Vec<_> = views.collect();
        TitleBar::new().h(BAR).pl_0().border_0().child(
            div()
                .size_full()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(SIDE)
                        .flex_none()
                        .pl_4()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icones::draw(include_bytes!("../assets/logo.svg"), 20., cx))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Ariane")),
                )
                .children(strips)
                .child(
                    div()
                        .flex_none()
                        .px_1()
                        .flex()
                        .items_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .occlude()
                        .child(segments(palette(cx)).mr_2().children(views))
                        .child(
                            icon_button("volets", IconName::Columns2, "Un ou deux volets (F3)", two, cx)
                                .on_click(cx.listener(|this, _, window, cx| this.split(window, cx))),
                        )
                        // La vue Espace et les paramètres prennent toute la largeur : pas d'aperçu à côté.
                        .when(!space && !settings, |bar| {
                            bar.child(
                                icon_button(
                                    "panneau",
                                    IconName::PanelRight,
                                    "Aperçu (Alt+P)",
                                    panel && !self.history,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(false, window, cx))),
                            )
                        })
                        .child(
                            icon_button(
                                "histoire",
                                IconName::GitCommitVertical,
                                "Fil des actions (Ctrl+J)",
                                panel && self.history,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(true, window, cx))),
                        ),
                ),
        )
    }

    fn toggle_panel(&mut self, history: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open = !(Settings::get(cx).panel && self.history == history);
        self.history = history;
        Settings::change(cx, |settings| settings.panel = open);
        self.update_preview(window, cx);
        cx.notify();
    }

    fn tab_strip(&self, pane: usize, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Pane { tabs, active } = &self.panes[pane];
        let tabs = tabs.iter().enumerate().map(|(at, tab)| {
            let current = at == *active;
            let browser = tab.read(cx);
            let dest = browser.folder().map(Path::to_path_buf);
            let symbol = |icon, color| Icon::new(icon).size(px(16.)).flex_none().text_color(color).into_any_element();
            let icon = match &browser.place {
                Place::Home => symbol(IconName::House, p.fil),
                Place::Bin => symbol(IconName::Trash, kind_color(Kind::App, cx)),
                Place::Settings => symbol(IconName::Settings, p.accent),
                Place::Folder(path) if path.parent().is_none() => {
                    icones::draw(icones::DRIVE, 16., cx).into_any_element()
                }
                Place::Folder(path) => match cx.global::<Lieux>().folders.iter().find(|(_, known)| known == path) {
                    Some((name, _)) => {
                        let (icon, color) = views::known_icon(name, cx);
                        symbol(icon, color)
                    }
                    None => icones::draw(icones::FOLDER, 16., cx).into_any_element(),
                },
            };
            div()
                .id(("onglet", pane * 1000 + at))
                .relative()
                .h(px(32.))
                .min_w(px(68.))
                .max_w(px(190.))
                .flex_shrink(1.)
                .pl_3()
                .pr_1()
                .gap_2()
                .flex()
                .items_center()
                .rounded(px(9.))
                .text_color(if current { p.ink } else { p.ink2 })
                .when(current, |tab| tab.bg(p.surface))
                .when(!current, |tab| tab.hover(|style| style.bg(p.surface.opacity(0.5))))
                .when(current && pane == self.pane && self.panes.len() > 1, |tab| {
                    // Avec deux volets, celui qui reçoit le clavier porte le point du fil.
                    tab.child(div().absolute().left(px(3.)).size(px(7.)).rounded_full().bg(p.fil))
                })
                .child(icon)
                .child(div().flex_1().min_w_0().truncate().child(browser.place.title()))
                .child(
                    icon_button(("fermer", pane * 1000 + at), IconName::X, "Fermer (Ctrl+W)", false, cx)
                        .size(px(20.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(pane, at, window, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.activate(pane, at, window, cx)))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close_tab(pane, at, window, cx)),
                )
                .when_some(dest, |tab, dest| self.drop_target(tab, dest, cx))
        });
        let tabs: Vec<_> = tabs.collect();
        div()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .gap_1()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .occlude()
                    .children(tabs),
            )
            .child(div().ml_1().occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                icon_button(("ajouter", pane), IconName::Plus, "Nouvel onglet (Ctrl+T)", false, cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.pane = pane;
                        this.open_tab(Place::Home, window, cx);
                    }),
                ),
            ))
    }

    /// Même règle que dans les listes : déposer ici déplace ou copie dans `dest`.
    fn drop_target(&self, element: Stateful<Div>, dest: PathBuf, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let to = dest.clone();
        let drop = |this: &mut Self, paths: &[PathBuf], dest: PathBuf, window: &mut Window, cx: &mut Context<Self>| {
            cx.stop_propagation();
            this.browser().update(cx, |browser, cx| browser.drop_here(paths, dest, window, cx));
        };
        element
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                drop(this, &dragged.paths(), dest.clone(), window, cx);
            }))
            .on_drop(cx.listener(move |this, dropped: &ExternalPaths, window, cx| {
                drop(this, dropped.paths(), to.clone(), window, cx);
            }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let here = self.here(cx);
        let places = cx.global::<Lieux>();
        let (folders, drives) = (places.folders.clone(), places.drives.clone());
        let pins = Settings::get(cx).pins.clone();
        let heading = |text: &'static str| div().px_4().pt_5().pb_1().text_size(px(12.)).text_color(p.ink3).child(text);
        let row = |id: ElementId, path: PathBuf, icon: AnyElement, name: String, cx: &mut Context<Self>| {
            let current = here.as_ref() == Some(&path);
            let (to, tab) = (path.clone(), path.clone());
            let row = div()
                .id(id)
                .mx_2()
                .h(px(32.))
                .px_2()
                .gap(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_color(if current { p.ink } else { p.ink2 })
                .when(current, |row| row.bg(p.select))
                .when(!current, |row| row.hover(|style| style.bg(p.hover).text_color(p.ink)))
                .child(icon)
                .child(div().flex_1().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.modifiers().control {
                        this.open_tab(Place::Folder(to.clone()), window, cx);
                    } else {
                        this.go(to.clone(), window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.open_tab(Place::Folder(tab.clone()), window, cx)),
                );
            self.drop_target(row, path, cx)
        };
        let home = self.browser().read(cx).place == Place::Home;
        let mut list = div().id("lieux").size_full().overflow_y_scroll().pb_3().text_size(px(13.)).child(
            div()
                .id("accueil")
                .mx_2()
                .mt_1()
                .h(px(32.))
                .px_2()
                .gap(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_color(if home { p.ink } else { p.ink2 })
                .when(home, |row| row.bg(p.select))
                .when(!home, |row| row.hover(|style| style.bg(p.hover).text_color(p.ink)))
                .child(Icon::new(IconName::House).size(px(18.)).flex_none().text_color(p.fil))
                .child("Accueil")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.browser().update(cx, |browser, cx| browser.go(Place::Home, window, cx));
                })),
        );
        let bin = self.browser().read(cx).place == Place::Bin;
        let settings = self.browser().read(cx).place == Place::Settings;
        let map = self.here(cx).is_some() && self.browser().read(cx).view == View::Map;
        let tool = |id: &'static str, icon: IconName, color: Kind, on: bool, cx: &App| {
            div()
                .id(id)
                .mx_2()
                .h(px(32.))
                .px_2()
                .gap(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_color(if on { p.ink } else { p.ink2 })
                .when(on, |row| row.bg(p.select))
                .when(!on, |row| row.hover(|style| style.bg(p.hover).text_color(p.ink)))
                .child(Icon::new(icon).size(px(18.)).flex_none().text_color(kind_color(color, cx)))
                .child(id)
        };
        list = list
            .child(
                tool("Analyser l’espace", IconName::ChartPie, Kind::Code, map, cx)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(MapView), cx)),
            )
            .child(
                tool("Faire le ménage", IconName::Sparkles, Kind::Folder, false, cx)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(Clean), cx)),
            )
            .child(
                div()
                    .id("menu-corbeille")
                    .child(
                        tool("Corbeille", IconName::Trash, Kind::App, bin, cx)
                            .drag_over::<Dragged>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
                            .on_drop(cx.listener(|this, dragged: &Dragged, window, cx| {
                                cx.stop_propagation();
                                this.trash(dragged.paths(), window, cx);
                            }))
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowBin), cx)),
                    )
                    .context_menu(|menu, _, _| {
                        menu.item(
                            PopupMenuItem::new("Vider la corbeille…")
                                .icon(Icon::new(IconName::Trash))
                                .on_click(|_, window, cx| window.dispatch_action(Box::new(EmptyBin), cx)),
                        )
                    }),
            );
        if !pins.is_empty() {
            list = list.child(heading("Épinglés"));
        }
        for (i, path) in pins.into_iter().enumerate() {
            let this = cx.entity().downgrade();
            let pin = path.clone();
            let icon = icones::draw(icones::FOLDER, 18., cx).into_any_element();
            let row = row(("epingle", i).into(), path.clone(), icon, folder_name(&path), cx);
            list = list.child(div().id(("menu", i)).child(row).context_menu(move |menu, _, _| {
                let (this, pin) = (this.clone(), pin.clone());
                menu.item(PopupMenuItem::new("Détacher").icon(Icon::new(IconName::PinOff)).on_click(move |_, _, cx| {
                    Settings::change(cx, |settings| settings.pins.retain(|path| *path != pin));
                    let _ = this.update(cx, |_, cx| cx.notify());
                }))
            }));
        }
        list = list.child(heading("Dossiers"));
        for (i, (name, path)) in folders.into_iter().enumerate() {
            let (icon, color) = views::known_icon(name, cx);
            let icon = Icon::new(icon).size(px(18.)).flex_none().text_color(color).into_any_element();
            list = list.child(row(("dossier", i).into(), path, icon, name.into(), cx));
        }
        list = list.child(heading("Disques"));
        for (i, drive) in drives.into_iter().enumerate() {
            let share = drive.total.saturating_sub(drive.free) as f32 / drive.total.max(1) as f32;
            let icon = icones::draw(icones::DRIVE, 18., cx).into_any_element();
            let name = format!("{} {}", folder_name(&drive.path), drive.label);
            let bar = div().absolute().left(px(36.)).right(px(10.)).bottom(px(1.)).child(gauge(share, 4., cx));
            let row = row(("disque", i).into(), drive.path, icon, name, cx);
            list = list.child(row.relative().h(px(38.)).child(bar));
        }
        div().w(SIDE).flex_none().h_full().flex().flex_col().child(div().flex_1().min_h_0().child(list)).child(
            tool("Paramètres", IconName::Settings, Kind::Document, settings, cx)
                .flex_none()
                .mt_1()
                .text_size(px(13.))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(Preferences), cx)),
        )
    }

    /// L'étagère : des fichiers gardés sous la main d'un dossier à l'autre.
    fn shelf(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = palette(cx);
        if self.shelf.is_empty() && !cx.has_active_drag() {
            return None;
        }
        let add = |this: &mut Self, paths: &[PathBuf], cx: &mut Context<Self>| {
            cx.stop_propagation();
            this.put_on_shelf(paths.to_vec(), cx);
        };
        let chips = self.shelf.iter().enumerate().map(|(i, path)| {
            let kind = if path.is_dir() {
                ariane_core::entree::Kind::Folder
            } else {
                ariane_core::entree::Kind::of_extension(ariane_core::entree::extension(&folder_name(path)))
            };
            div()
                .id(("pose", i))
                .h(px(28.))
                .pl_2()
                .pr_1()
                .gap_2()
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(8.))
                .bg(p.hover)
                .child(icones::file(kind, &folder_name(path), 18., cx))
                .child(div().max_w(px(160.)).truncate().child(folder_name(path)))
                .child(icon_button(("oter", i), IconName::X, "Retirer de l’étagère", false, cx).size(px(20.)).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.shelf.remove(i);
                        cx.notify();
                    }),
                ))
                .on_drag(Dragged::of(vec![path.clone()]), |dragged, _, _, cx| dragged.start(cx))
        });
        let chips: Vec<_> = chips.collect();
        let empty = chips.is_empty();
        let bring = |id: &'static str, label: &'static str, copy: bool, cx: &mut Context<Self>| {
            Button::new(id).label(label).small().outline().on_click(cx.listener(move |this, _, window, cx| {
                if let Some(dest) = this.here(cx) {
                    this.transfer(this.shelf.clone(), dest, copy, window, cx);
                }
            }))
        };
        Some(
            div()
                .id("etagere")
                .h(px(46.))
                .mx_2()
                .mt_2()
                .px_3()
                .gap_3()
                .flex()
                .items_center()
                .rounded(px(12.))
                .bg(p.surface)
                .text_size(px(13.))
                .drag_over::<Dragged>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
                .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.fil.opacity(0.25)))
                .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| add(this, &dragged.paths(), cx)))
                .on_drop(cx.listener(move |this, dropped: &ExternalPaths, _, cx| add(this, dropped.paths(), cx)))
                .child(
                    div()
                        .id("tout")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .text_color(p.ink2)
                        .child(Icon::new(IconName::Library).size(px(16.)))
                        .child("Étagère")
                        .when(!empty, |all| {
                            all.cursor_grab()
                                .on_drag(Dragged::of(self.shelf.clone()), |dragged, _, _, cx| dragged.start(cx))
                        }),
                )
                .when(empty, |shelf| {
                    shelf.child(
                        div().text_color(p.ink3).child("Dépose ici pour garder sous la main d’un dossier à l’autre"),
                    )
                })
                .child(div().id("poses").flex_1().min_w_0().flex().gap_2().overflow_x_scroll().children(chips))
                .when(!empty, |shelf| {
                    shelf
                        .child(bring("copier-ici", "Copier ici", true, cx))
                        .child(bring("deplacer-ici", "Déplacer ici", false, cx))
                        .child(Button::new("vider").label("Vider").small().ghost().on_click(cx.listener(
                            |this, _, _, cx| {
                                this.shelf.clear();
                                cx.notify();
                            },
                        )))
                }),
        )
    }

    fn put_on_shelf(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            if !self.shelf.contains(&path) {
                self.shelf.push(path);
            }
        }
        cx.notify();
    }

    fn drop_offer(&mut self, cx: &mut Context<Self>) {
        self.offer = None;
        cx.notify();
    }

    /// L'action qui vient de finir, avec son retour en arrière. Le fil la garde ensuite.
    fn last_action(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = palette(cx);
        let knot = self.fil.get(self.offer.as_ref()?.0)?.clone();
        let label = if knot.undone { format!("Annulé : {}", knot.label) } else { knot.label.clone() };
        let button = if knot.undone { "Rétablir" } else { "Annuler" };
        let bar = div()
            .h(px(36.))
            .w_full()
            .flex_none()
            .px_4()
            .gap_2()
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(p.ink2)
            .child(div().w(px(12.)).h(px(2.)).bg(p.fil))
            .child(
                div()
                    .size(px(8.))
                    .flex_none()
                    .rounded_full()
                    .border_2()
                    .border_color(p.fil)
                    .when(!knot.undone, |dot| dot.bg(p.fil)),
            )
            .child(
                div()
                    .id("derniere")
                    .min_w_0()
                    .truncate()
                    .hover(|style| style.text_color(p.ink))
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(true, window, cx))),
            )
            .when(!knot.steps.is_empty(), |bar| {
                bar.child(
                    div()
                        .id("retour-arriere")
                        .flex_none()
                        .px_2()
                        .rounded(px(4.))
                        .text_color(p.ink)
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(|style| style.bg(p.hover))
                        .child(button)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.flip(Some(knot.clone()), window, cx);
                        })),
                )
            })
            .child(
                icon_button("fermer-offre", IconName::X, "Fermer", false, cx)
                    .size(px(20.))
                    .on_click(cx.listener(|this, _, _, cx| this.drop_offer(cx))),
            );
        Some(bar)
    }

    /// Le volet de droite : le fil des actions, ou l'aperçu là où il y a la place.
    fn has_panel(&self, cx: &App) -> bool {
        let browser = self.browser();
        let browser = browser.read(cx);
        Settings::get(cx).panel && (self.history || !browser.in_space() && browser.place != Place::Settings)
    }

    fn history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let knots = self.fil.knots();
        let last = knots.len().saturating_sub(1);
        let rows = knots.iter().rev().enumerate().map(|(i, one)| {
            let when = human_date(std::time::UNIX_EPOCH + std::time::Duration::from_secs(one.time));
            let (can, flipped) = (!one.steps.is_empty(), one.clone());
            div()
                .id(("noeud", one.id as usize))
                .min_h(px(54.))
                .pl_2()
                .pr_3()
                .flex()
                .hover(|style| style.bg(p.hover))
                .child(knot(i == 0, i == last, !one.undone, p).h_auto())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py_2()
                        .child(
                            div()
                                .line_clamp(3)
                                .line_height(px(17.))
                                .when(one.undone, |label| label.text_color(p.ink3).line_through())
                                .child(one.label.clone()),
                        )
                        .child(
                            div()
                                .pt(px(2.))
                                .flex()
                                .justify_between()
                                .text_size(px(12.))
                                .text_color(p.ink3)
                                .child(when)
                                .child(match can {
                                    true => div()
                                        .id("changer")
                                        .text_color(p.ink2)
                                        .hover(|style| style.text_color(p.ink))
                                        .child(if one.undone { "Rétablir" } else { "Annuler" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.flip(Some(flipped.clone()), window, cx);
                                        })),
                                    false => div().id("changer").child("Sans retour"),
                                }),
                        ),
                )
        });
        let rows: Vec<_> = rows.collect();
        div()
            .id("histoire-liste")
            .size_full()
            .overflow_y_scroll()
            .text_size(px(13.))
            .child(div().px_4().py_4().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Le fil des actions"))
            .when(rows.is_empty(), |list| {
                list.child(div().px_4().text_color(p.ink2).child(
                    "Rien pour l’instant. Copies, déplacements, noms changés et corbeille apparaîtront ici, et chacun pourra être annulé.",
                ))
            })
            .children(rows)
    }

    fn over(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let p = palette(cx);
        let sheet = |view: AnyElement| {
            div()
                .w(relative(0.84))
                .h(relative(0.84))
                .rounded(px(16.))
                .bg(p.raised)
                .border_1()
                .border_color(p.line)
                .shadow_lg()
                .overflow_hidden()
                .child(view)
        };
        let (view, top) = match self.over.as_ref()? {
            Over::Palette(view) => (div().child(view.clone()), true),
            Over::Look => (sheet(self.preview.clone().into_any_element()), false),
            Over::Rename(view) => (sheet(view.clone().into_any_element()), false),
            Over::Duplicates(view) => (sheet(view.clone().into_any_element()), false),
            Over::Cleanup(view) => (sheet(view.clone().into_any_element()), false),
            Over::FirstSteps(view) => (sheet(view.clone().into_any_element()).w(px(640.)).h(px(410.)), false),
        };
        Some(
            div()
                .id("voile")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .when(top, |veil| veil.items_start().pt(px(84.)))
                .when(!top, |veil| veil.items_center())
                .bg(hsla(0.56, 0.3, 0.06, if p.dark { 0.45 } else { 0.2 }))
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| {
                    // Un clic à côté ne doit pas faire disparaître les premiers pas pour de bon.
                    if !matches!(this.over, Some(Over::FirstSteps(_))) {
                        this.close_over(window, cx);
                    }
                }))
                .child(view.occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())),
        )
    }
}

/// Erreurs d'un travail, regroupées pour tenir dans une notification.
fn errors_in_words(errors: &[(PathBuf, String)]) -> String {
    let mut text: Vec<String> =
        errors.iter().take(4).map(|(path, why)| format!("« {} » : {why}", folder_name(path))).collect();
    if errors.len() > 4 {
        text.push(format!("et {} autres erreurs", errors.len() - 4));
    }
    text.join("\n")
}

macro_rules! on_browser {
    ($root:expr, $cx:expr, $($action:ty => $do:expr;)*) => {
        $root$(.on_action($cx.listener(|this: &mut Shell, _: &$action, window: &mut Window, cx: &mut Context<Shell>| {
            this.browser().update(cx, |browser, cx| {
                let act: fn(&mut Browser, &mut Window, &mut Context<Browser>) = $do;
                act(browser, window, cx)
            });
        })))*
    };
}

macro_rules! on_shell {
    ($root:expr, $cx:expr, $($action:ty => $do:expr;)*) => {
        $root$(.on_action($cx.listener(|this: &mut Shell, _: &$action, window: &mut Window, cx: &mut Context<Shell>| {
            let act: fn(&mut Shell, &mut Window, &mut Context<Shell>) = $do;
            act(this, window, cx)
        })))*
    };
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let panel = self.has_panel(cx);
        let look = matches!(self.over, Some(Over::Look));
        let panes: Vec<_> = self
            .panes
            .iter()
            .map(|pane| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .rounded(px(14.))
                    .bg(p.surface)
                    .child(pane.tabs[pane.active].clone())
            })
            .collect();
        let root = div()
            .id("ariane")
            .key_context("Ariane")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.chrome)
            .text_color(p.ink)
            .on_drag_move(cx.listener(Self::drag_left))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let Some(Over::FirstSteps(view)) = &this.over else { return };
                match event.keystroke.key.as_str() {
                    // Un bouton choisi au clavier répond déjà lui-même à Entrée.
                    "enter" if this.focus.is_focused(window) => view.update(cx, |view, cx| view.next(cx)),
                    "right" => view.update(cx, |view, cx| view.go(view.step + 1, cx)),
                    "left" => view.update(cx, |view, cx| view.back(cx)),
                    _ => {}
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.over.is_some() {
                    cx.stop_propagation();
                    this.close_over(window, cx);
                }
            }));
        let root = on_browser! { root, cx,
            Back => |browser, window, cx| browser.go_back(window, cx);
            Forward => |browser, window, cx| browser.go_forward(window, cx);
            Up => |browser, window, cx| browser.go_up(window, cx);
            DownTrail => |browser, window, cx| browser.go_down_trail(window, cx);
            Rename => |browser, window, cx| browser.rename(window, cx);
            Refresh => |browser, _, cx| browser.reload(cx);
            Measure => |browser, _, cx| browser.measure(cx);
            ListView => |browser, _, cx| browser.set_view(View::List, cx);
            GridView => |browser, _, cx| browser.set_view(View::Grid, cx);
            ColumnsView => |browser, _, cx| browser.set_view(View::Columns, cx);
            MapView => |browser, window, cx| browser.show_space(window, cx);
            Filter => |browser, window, cx| browser.filter.update(cx, |filter, cx| filter.focus(window, cx));
        };
        let root = on_shell! { root, cx,
            NewTab => |this, window, cx| this.open_tab(Place::Home, window, cx);
            CloseTab => |this, window, cx| this.close_tab(this.pane, this.panes[this.pane].active, window, cx);
            ReopenTab => |this, window, cx| {
                if let Some(place) = this.closed.pop() {
                    this.open_tab(place, window, cx);
                }
            };
            NextTab => |this, window, cx| this.step_tab(2, window, cx);
            PreviousTab => |this, window, cx| this.step_tab(0, window, cx);
            Split => |this, window, cx| this.split(window, cx);
            OtherPane => |this, window, cx| {
                let other = (this.pane + 1) % this.panes.len();
                this.activate(other, this.panes[other].active, window, cx);
            };
            ToOtherPane => |this, window, cx| this.to_other_pane(true, window, cx);
            MoveToOtherPane => |this, window, cx| this.to_other_pane(false, window, cx);
            OpenInTab => |this, window, cx| {
                let paths = this.chosen(cx);
                paths.into_iter().filter(|path| path.is_dir()).for_each(|path| this.show(path, window, cx));
            };
            Look => |this, window, cx| this.look(window, cx);
            Palette => |this, window, cx| this.open_palette(String::new(), window, cx);
            EditPath => |this, window, cx| {
                let here = this.here(cx).map(|path| format!("{}\\", path.to_string_lossy().trim_end_matches('\\')));
                this.open_palette(here.unwrap_or_default(), window, cx);
            };
            CopyFiles => |this, window, cx| this.put(false, window, cx);
            CutFiles => |this, window, cx| this.put(true, window, cx);
            PasteFiles => |this, window, cx| this.paste(window, cx);
            CopyPath => |this, _, cx| {
                let mut paths = this.chosen(cx);
                if paths.is_empty() {
                    paths.extend(this.here(cx));
                }
                let text: Vec<_> = paths.iter().map(|path| path.to_string_lossy()).collect();
                cx.write_to_clipboard(ClipboardItem::new_string(text.join("\r\n")));
            };
            Trash => |this, window, cx| {
                if !this.purge(window, cx) {
                    this.trash(this.chosen(cx), window, cx)
                }
            };
            Erase => |this, window, cx| {
                if !this.purge(window, cx) {
                    this.erase(this.chosen(cx), "", window, cx)
                }
            };
            Restore => |this, window, cx| this.restore(window, cx);
            EmptyBin => |this, window, cx| this.empty_bin(window, cx);
            ShowBin => |this, window, cx| this.browser().update(cx, |browser, cx| {
                browser.go(Place::Bin, window, cx);
                browser.focus.focus(window, cx);
            });
            NewFolder => |this, _, cx| this.create(false, cx);
            NewFile => |this, _, cx| this.create(true, cx);
            Extract => |this, _, cx| {
                let browser = this.browser().read(cx);
                let archives = browser.chosen().into_iter().filter(|e| e.kind == Kind::Archive && e.origin.is_none());
                let paths: Vec<_> = archives.map(|e| e.path.clone()).collect();
                if !paths.is_empty() {
                    this.run(Job::Extract(paths), cx);
                }
            };
            Zip => |this, _, cx| {
                let sources = this.chosen(cx);
                if let Some(to) = ops::zip_name(&sources) {
                    this.run(Job::Zip { sources, to }, cx);
                }
            };
            Undo => |this, window, cx| {
                this.fil = fil::load(FIL);
                this.flip(this.fil.to_undo().cloned(), window, cx)
            };
            Redo => |this, window, cx| {
                this.fil = fil::load(FIL);
                this.flip(this.fil.to_redo().cloned(), window, cx)
            };
            History => |this, window, cx| this.toggle_panel(true, window, cx);
            Preview => |this, window, cx| this.toggle_panel(false, window, cx);
            ToShelf => |this, _, cx| this.put_on_shelf(this.chosen(cx), cx);
            Pin => |this, _, cx| this.toggle_pin(cx);
            Duplicates => |this, window, cx| this.find_duplicates(window, cx);
            Clean => |this, window, cx| this.clean(window, cx);
            Properties => |this, _, cx| {
                let Some(path) = this.chosen(cx).into_iter().next().or_else(|| this.here(cx)) else { return };
                cx.background_spawn(async move { win::properties(&path) }).detach();
            };
            SystemMenu => |this, _, cx| {
                let paths = this.chosen(cx);
                if !paths.is_empty() {
                    win::system_menu(paths);
                }
            };
            Terminal => |this, window, cx| {
                if let Some(dir) = this.here(cx)
                    && let Err(error) = win::terminal(&dir)
                {
                    window.push_notification(Notification::error(format!("Pas de terminal : {error}")), cx);
                }
            };
            ToggleHidden => |this, window, cx| this.change_settings(|s| s.hidden = !s.hidden, window, cx);
            ToggleSizes => |this, window, cx| {
                // Le mode performance suspend la mesure : la demander en fait sortir.
                let edit = |s: &mut Settings| (s.sizes, s.performance) = (!s.sizes || s.performance, false);
                this.change_settings(edit, window, cx)
            };
            Preferences => |this, window, cx| this.open_settings(window, cx);
            FirstRun => |this, window, cx| this.first_steps(window, cx);
            ToggleWinE => |this, window, cx| {
                let on = !win::has_win_e();
                let note = match win::set_win_e(on) {
                    Ok(true) => {
                        let title = "Relancer l’Explorateur maintenant ?".into();
                        let lines = vec![
                            "Win+E changera après ce redémarrage, ou à ta prochaine ouverture de session.".into(),
                            "La barre des tâches disparaît quelques secondes. Les dossiers ouverts dans l’Explorateur \
                             se ferment et ses copies en cours s’arrêtent."
                                .into(),
                        ];
                        let run: Answer = Rc::new(|_, window, cx| {
                            if let Err(error) = win::restart_explorer() {
                                let text = format!("L’Explorateur n’a pas pu être relancé : {error}");
                                window.push_notification(Notification::error(text), cx);
                            }
                        });
                        this.ask(title, lines, vec![("Relancer", run)], false, window, cx);
                        return;
                    }
                    Ok(false) if on => Notification::success("Win+E ouvre maintenant Ariane."),
                    Ok(false) => Notification::success("Win+E ouvre de nouveau l’Explorateur de Windows."),
                    Err(error) => Notification::error(format!("Win+E n’a pas pu être changé : {error}")),
                };
                window.push_notification(note, cx);
            };
            TogglePerformance => |this, window, cx| {
                this.change_settings(|s| s.performance = !s.performance, window, cx)
            };
            ToggleVerify => |this, window, cx| this.change_settings(|s| s.verify = !s.verify, window, cx);
            ThemeSystem => |this, window, cx| this.change_settings(|s| s.theme = Mode::System, window, cx);
            ThemeLight => |this, window, cx| this.change_settings(|s| s.theme = Mode::Light, window, cx);
            ThemeDark => |this, window, cx| this.change_settings(|s| s.theme = Mode::Dark, window, cx);
        };
        root.child(self.title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(self.sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .gap_2()
                            .pr(px(if panel { 0. } else { 8. }))
                            .children(panes),
                    )
                    .when(panel, |row| {
                        let panel = div().w(PANEL).flex_none().h_full();
                        row.child(match (self.history, look) {
                            (true, _) => panel.child(self.history(cx)),
                            (_, true) => panel,
                            _ => panel.child(self.preview.clone()),
                        })
                    }),
            )
            .child(self.transfers.clone())
            .children(self.shelf(cx))
            .children(self.last_action(cx))
            .when(self.offer.is_none(), |root| root.child(div().h(px(8.)).flex_none()))
            .children(self.over(cx))
    }
}
