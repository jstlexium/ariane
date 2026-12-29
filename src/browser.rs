//! Un onglet : où l'on est, ce qu'on y voit, ce qui est choisi.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};

use ariane_core::entree::{self, Entry, Sort, SortKey};
use ariane_core::git::{self, Repo};
use ariane_core::ops::Job;
use ariane_core::requete::Query;
use ariane_core::tailles;
use ariane_core::{Stop, archives, recherche, renommage, win};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use notify::Watcher as _;

use crate::Lieux;
use crate::espace::Map;
use crate::lasso::Lasso;
use crate::reglages::{Settings, View};

const MAX_RESULTS: usize = 50_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Home,
    Folder(PathBuf),
    Bin,
    Settings,
}

impl Place {
    pub fn title(&self) -> String {
        match self {
            Place::Home => "Accueil".into(),
            Place::Folder(path) => folder_name(path),
            Place::Bin => "Corbeille".into(),
            Place::Settings => "Paramètres".into(),
        }
    }
}

pub fn folder_name(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.to_string_lossy().trim_end_matches('\\').to_string(),
    }
}

/// Tailles de dossiers déjà mesurées, communes à tous les onglets.
#[derive(Default)]
pub struct SizeCache(pub HashMap<PathBuf, u64>);
impl Global for SizeCache {}

impl SizeCache {
    /// Oublie les dossiers dont le contenu a changé, et tous leurs parents.
    pub fn forget(&mut self, changed: &[PathBuf]) {
        self.0.retain(|folder, _| !changed.iter().any(|path| path.starts_with(folder)));
    }
}

pub struct Search {
    pub running: bool,
    pub seen: Arc<AtomicU64>,
    pub capped: bool,
    stop: Stop,
}

pub enum Event {
    Moved,
    Selection,
    Focused,
    Run(Job),
    /// Déposer ici : copie si vrai, déplacement si faux, selon les disques sinon.
    Drop {
        paths: Vec<PathBuf>,
        dest: PathBuf,
        copy: Option<bool>,
    },
    OpenTab(PathBuf),
    /// Montrer en grand ce qui est choisi.
    Look,
    RenameMany(Vec<PathBuf>),
    Failed(String),
}

pub struct Browser {
    pub place: Place,
    /// Le point le plus lointain atteint : remonter garde le fil, pour pouvoir redescendre.
    pub trail: PathBuf,
    back: Vec<Place>,
    forward: Vec<Place>,
    /// Contenu du dossier, et des dossiers dépliés dans la liste.
    pub entries: Vec<Entry>,
    pub unfolded: HashSet<PathBuf>,
    /// Indices de `entries` à afficher, filtrés et triés.
    pub shown: Vec<usize>,
    pub selected: HashSet<PathBuf>,
    /// Éléments choisis dans la vue Espace, qui peuvent être plus profonds que ce dossier.
    pub picked: Vec<Entry>,
    pub cursor: Option<usize>,
    pub anchor: Option<usize>,
    pub view: View,
    pub sort: Sort,
    pub filter: Entity<InputState>,
    /// Catégorie ouverte dans les paramètres.
    pub section: usize,
    query: Query,
    pub search: Option<Search>,
    pub loading: bool,
    pub error: Option<String>,
    pub repo: Option<Repo>,
    pub largest: u64,
    pub measuring: bool,
    sizes_stop: Stop,
    pub map: Option<Map>,
    pub map_seen: Arc<AtomicU64>,
    pub map_scanning: bool,
    map_stop: Stop,
    pub map_area: tailles::Rect,
    /// Voisins affichés par la vue en colonnes : dossier parent et dossier sous le curseur.
    pub parent: Vec<Entry>,
    pub child: Option<(PathBuf, Vec<Entry>)>,
    pub renaming: Option<(PathBuf, Entity<InputState>, Subscription)>,
    reveal: Vec<PathBuf>,
    watcher: Option<notify::RecommendedWatcher>,
    generation: u64,
    pub focus: FocusHandle,
    /// Le clic en cours a touché un élément, pas le vide.
    pub hit: bool,
    pub lasso: Option<Lasso>,
    /// Le lasso a bougé : le relâchement n'est pas un clic.
    pub swept: bool,
    pub scroll: UniformListScrollHandle,
    pub parent_scroll: UniformListScrollHandle,
    pub columns: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Event> for Browser {}

impl Focusable for Browser {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Browser {
    pub fn new(place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx));
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.subscribe_in(&filter, window, Self::on_filter),
            cx.on_focus_in(&focus, window, |_, _, cx| cx.emit(Event::Focused)),
            cx.on_release(|browser, cx| browser.leave_map(cx)),
        ];
        let settings = Settings::get(cx);
        let mut browser = Browser {
            place: Place::Home,
            trail: PathBuf::new(),
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            unfolded: HashSet::new(),
            shown: Vec::new(),
            selected: HashSet::new(),
            picked: Vec::new(),
            cursor: None,
            anchor: None,
            view: settings.view,
            sort: settings.view.sort(settings.sort),
            filter,
            section: 0,
            query: Query::default(),
            search: None,
            loading: false,
            error: None,
            repo: None,
            largest: 0,
            measuring: false,
            sizes_stop: Stop::default(),
            map: None,
            map_seen: Arc::default(),
            map_scanning: false,
            map_stop: Stop::default(),
            map_area: tailles::Rect { x: 0., y: 0., w: 0., h: 0. },
            parent: Vec::new(),
            child: None,
            renaming: None,
            reveal: Vec::new(),
            watcher: None,
            generation: 0,
            focus,
            hit: false,
            lasso: None,
            swept: false,
            scroll: UniformListScrollHandle::new(),
            parent_scroll: UniformListScrollHandle::new(),
            columns: 1,
            _subscriptions: subscriptions,
        };
        browser.enter(place, window, cx);
        browser
    }

    pub fn folder(&self) -> Option<&Path> {
        match &self.place {
            Place::Folder(path) => Some(path),
            Place::Home | Place::Bin | Place::Settings => None,
        }
    }

    // ---- Se déplacer ----

    pub fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if place == self.place && self.search.is_none() {
            return;
        }
        // En remontant, on retombe sur le dossier d'où l'on vient.
        if let (Some(from), Place::Folder(to)) = (self.folder(), &place)
            && let Ok(below) = from.strip_prefix(to)
            && let Some(first) = below.components().next()
        {
            self.reveal = vec![to.join(first)];
        } else if let Some(archive) = self.folder().and_then(archives::archive) {
            self.reveal = vec![archive];
        }
        self.back.push(self.place.clone());
        self.forward.clear();
        self.enter(place, window, cx);
    }

    fn enter(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_work();
        // Une lecture encore en route ne doit pas remplir le nouvel endroit.
        self.generation += 1;
        self.loading = false;
        if let Place::Folder(path) = &place
            && !self.trail.starts_with(path)
        {
            self.trail = path.clone();
        }
        self.place = place;
        self.sort = self.usual_sort(cx);
        self.entries.clear();
        self.unfolded.clear();
        self.shown.clear();
        self.selected.clear();
        self.picked.clear();
        self.leave_map(cx);
        (self.cursor, self.anchor, self.lasso) = (None, None, None);
        (self.search, self.error, self.repo, self.child, self.renaming) = (None, None, None, None, None);
        self.parent.clear();
        self.watcher = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.query = Query::default();
        let hint = if self.place == Place::Settings { "Chercher un paramètre" } else { "Filtrer ou chercher" };
        self.filter.update(cx, |filter, cx| {
            filter.set_placeholder(hint, window, cx);
            filter.set_value("", window, cx);
        });
        self.load(cx);
        self.watch(cx);
        cx.emit(Event::Moved);
        cx.notify();
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.back.pop() {
            self.forward.push(self.place.clone());
            self.enter(place, window, cx);
        }
    }

    pub fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.forward.pop() {
            self.back.push(self.place.clone());
            self.enter(place, window, cx);
        }
    }

    pub fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let up = match self.folder() {
            Some(path) => archives::above(path).map_or(Place::Home, Place::Folder),
            None => return,
        };
        self.go(up, window, cx);
    }

    /// Redescend d'un cran le long du fil déjà parcouru.
    pub fn go_down_trail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.folder() {
            Some(path) => {
                self.trail.strip_prefix(path).ok().and_then(|below| Some(path.join(below.components().next()?)))
            }
            None => self.trail.ancestors().last().filter(|root| !root.as_os_str().is_empty()).map(Path::to_path_buf),
        };
        if let Some(next) = next {
            self.go(Place::Folder(next), window, cx);
        }
    }

    // ---- Lire le dossier ----

    /// Oublie la mesure, et l'image de la carte avec elle.
    fn leave_map(&mut self, cx: &mut App) {
        for image in self.map.take().into_iter().flat_map(|mut map| map.chart.images()) {
            cx.drop_image(image, None);
        }
    }

    fn stop_work(&mut self) {
        self.sizes_stop.stop();
        self.map_stop.stop();
        self.map_scanning = false;
        self.measuring = false;
        if let Some(search) = &self.search {
            search.stop.stop();
        }
    }

    /// Relit le dossier. L'affichage actuel reste jusqu'à l'arrivée du nouveau.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if self.place == Place::Bin {
            return self.load_bin(cx);
        }
        let Some(dir) = self.folder().map(Path::to_path_buf) else { return };
        if self.search.is_some() {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.loading = self.entries.is_empty();
        let in_columns = self.view == View::Columns;
        let unfolded = self.unfolded.clone();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn({
                    let dir = dir.clone();
                    async move {
                        let parent = archives::above(&dir)
                            .filter(|_| in_columns)
                            .and_then(|parent| entree::read_dir(&parent).ok());
                        let entries = entree::read_dir(&dir).map(|mut entries| {
                            entries.extend(unfolded.iter().filter_map(|open| entree::read_dir(open).ok()).flatten());
                            entries
                        });
                        (entries, parent.unwrap_or_default())
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.loaded(dir, read, cx);
                }
            });
        })
        .detach();
    }

    fn load_bin(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.loading = self.entries.is_empty();
        cx.spawn(async move |this, cx| {
            let read = cx.background_spawn(async { entree::read_bin() }).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                let at = this.cursor.and_then(|c| this.at(c)).map(|entry| entry.path.clone());
                this.error = read.as_ref().err().map(|error| format!("Lecture impossible : {error}"));
                this.entries = read.unwrap_or_default();
                // Windows a noté la taille des dossiers en les supprimant.
                let folders = this.entries.iter().filter(|entry| entry.is_dir());
                cx.global_mut::<SizeCache>().0.extend(folders.map(|entry| (entry.path.clone(), entry.size)));
                this.arrange(cx);
                this.cursor = at.and_then(|path| this.position(&path));
                this.anchor = this.cursor;
                cx.emit(Event::Selection);
            });
        })
        .detach();
    }

    /// Relecture demandée : les tailles sont mesurées à nouveau.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let folders: Vec<PathBuf> = self.entries.iter().filter(|e| e.is_dir()).map(|e| e.path.clone()).collect();
        cx.global_mut::<SizeCache>().forget(&folders);
        self.leave_map(cx);
        self.load(cx);
    }

    fn loaded(&mut self, dir: PathBuf, read: (std::io::Result<Vec<Entry>>, Vec<Entry>), cx: &mut Context<Self>) {
        self.loading = false;
        cx.notify();
        let at = self.cursor.and_then(|c| self.at(c)).map(|entry| entry.path.clone());
        match read.0 {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(error) => {
                self.entries.clear();
                self.error = Some(match error.kind() {
                    std::io::ErrorKind::NotFound => "Ce dossier n’existe plus.".into(),
                    std::io::ErrorKind::PermissionDenied => "Windows refuse l’accès à ce dossier.".into(),
                    _ => format!("Lecture impossible : {error}"),
                });
            }
        }
        self.parent = read.1;
        self.parent.retain(|entry| entry.is_dir() && (!entry.hidden || Settings::get(cx).hidden));
        self.parent.sort_by(|a, b| entree::natural(&a.name, &b.name));
        if let Some(at) = self.parent.iter().position(|entry| entry.path == dir) {
            self.parent_scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
        self.arrange(cx);
        // Des éléments ont pu apparaître avant le curseur.
        self.cursor = at.and_then(|path| self.position(&path));
        self.anchor = self.cursor;
        if !self.reveal.is_empty() {
            let wanted = std::mem::take(&mut self.reveal);
            self.select_paths(&wanted, cx);
        }
        // Mesurer la racine d'un disque lirait tout le disque : seulement à la demande.
        let settings = Settings::get(cx);
        if settings.sizes && !settings.performance && dir.parent().is_some() && win::has_bin(&dir) {
            self.measure(cx);
        }
        if self.view == View::Map && self.map.is_none() {
            self.scan_map(cx);
        }
        cx.emit(Event::Selection);
        cx.spawn(async move |this, cx| {
            let repo = cx.background_spawn(async move { git::status(&dir).map(|repo| (dir, repo)) }).await;
            let _ = this.update(cx, |this, cx| {
                this.repo = repo.filter(|(dir, _)| this.folder() == Some(dir)).map(|(_, repo)| repo);
                cx.notify();
            });
        })
        .detach();
    }

    /// Suit les changements du dossier. Les rafales sont regroupées.
    pub fn watch(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.folder().map(Path::to_path_buf) else { return };
        let unfolded = self.unfolded.clone();
        let (send, receive) = async_channel::bounded(1);
        cx.spawn(async move |this, cx| {
            let watcher = cx
                .background_spawn({
                    let dir = dir.clone();
                    async move {
                        let mut watcher = notify::recommended_watcher(move |_| {
                            let _ = send.try_send(());
                        })
                        .ok()?;
                        watcher.watch(&dir, notify::RecursiveMode::NonRecursive).ok()?;
                        for open in &unfolded {
                            let _ = watcher.watch(open, notify::RecursiveMode::NonRecursive);
                        }
                        Some(watcher)
                    }
                })
                .await;
            let kept = this.update(cx, |this, _| {
                let same = this.folder() == Some(&dir);
                if same {
                    this.watcher = watcher;
                }
                same
            });
            if !kept.unwrap_or(false) {
                return;
            }
            while receive.recv().await.is_ok() {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let _ = receive.try_recv();
                if this.update(cx, |this, cx| this.load(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Windows refuse de déplacer un dossier surveillé : on lâche ceux qui sont concernés.
    pub fn release(&mut self, paths: &[PathBuf]) {
        let mut watched = self.folder().into_iter().chain(self.unfolded.iter().map(PathBuf::as_path));
        if watched.any(|dir| paths.iter().any(|path| dir.starts_with(path))) {
            self.watcher = None;
        }
    }

    /// Après une opération : si le dossier a disparu, on remonte au premier parent encore là.
    pub fn settle(&mut self, changed: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if self.place == Place::Bin {
            return self.load(cx);
        }
        let Some(dir) = self.folder().map(Path::to_path_buf) else { return };
        // Choisis dans la vue Espace, puis partis du disque : plus rien à montrer.
        self.picked.retain(|entry| entry.path.symlink_metadata().is_ok());
        if dir.is_dir() {
            if self.watcher.is_none() {
                self.watch(cx);
            }
            if let Some(map) = &mut self.map {
                map.forget(changed);
                // Une mesure courte est refaite tout de suite, pendant que la carte reste affichée.
                if self.view == View::Map && map.took < Duration::from_secs(3) {
                    self.scan_map(cx);
                }
            }
            if self.search.is_some() {
                // Les résultats restent, sauf ceux qui viennent de partir.
                let gone = |path: &Path| changed.iter().any(|one| path.starts_with(one)) && !path.exists();
                self.entries.retain(|entry| !gone(&entry.path));
                self.cursor = None;
                self.arrange(cx);
                return cx.notify();
            }
            return self.load(cx);
        }
        let parent = archives::steps(&dir).find(|a| a.is_dir()).map_or(Place::Home, Place::Folder);
        self.trail = PathBuf::new();
        self.enter(parent, window, cx);
    }

    /// Au prochain chargement, choisit ces éléments.
    pub fn reveal(&mut self, paths: Vec<PathBuf>) {
        self.reveal = paths;
    }

    /// Filtre et trie ce qui est chargé, en gardant le curseur sur le même élément.
    pub fn arrange(&mut self, cx: &mut Context<Self>) {
        let at = self.cursor.and_then(|c| self.shown.get(c)).and_then(|i| self.entries.get(*i)).map(|e| e.path.clone());
        let hidden = Settings::get(cx).hidden;
        let now = SystemTime::now();
        // Pendant une recherche, la requête a déjà servi à trouver les résultats.
        let filtered = self.search.is_none() && !self.query.is_empty();
        let entries = &self.entries;
        let mut shown: Vec<usize> = (0..entries.len())
            .filter(|i| (hidden || !entries[*i].hidden) && (!filtered || self.query.matches(&entries[*i], now)))
            .collect();
        let sizes = &cx.global::<SizeCache>().0;
        let size =
            |entry: &Entry| if entry.is_dir() { sizes.get(&entry.path).copied().unwrap_or(0) } else { entry.size };
        shown.sort_by(|a, b| entree::compare(&entries[*a], &entries[*b], self.sort, size));
        if let Some(dir) = self.folder().filter(|_| self.search.is_none()) {
            shown = nest(&shown, entries, dir, &self.unfolded);
        }
        self.largest = shown.iter().map(|i| size(&entries[*i])).max().unwrap_or(0);
        self.shown = shown;
        let visible: HashSet<&Path> = self.shown.iter().map(|i| self.entries[*i].path.as_path()).collect();
        let picked = &self.picked;
        self.selected.retain(|path| visible.contains(path.as_path()) || picked.iter().any(|one| one.path == *path));
        self.cursor = at.and_then(|path| self.position(&path));
        self.anchor = self.cursor;
        cx.notify();
    }

    fn position(&self, path: &Path) -> Option<usize> {
        self.shown.iter().position(|i| self.entries[*i].path == path)
    }

    /// Vrai dans Documents, Images, Téléchargements… et ce qu'ils contiennent, et dans une archive.
    fn is_personal(&self, cx: &App) -> bool {
        self.folder().is_some_and(|dir| {
            archives::inside(dir) || cx.global::<Lieux>().folders.iter().any(|(_, known)| dir.starts_with(known))
        })
    }

    fn usual_sort(&self, cx: &App) -> Sort {
        let settings = Settings::get(cx);
        self.view.sort(if self.is_personal(cx) { settings.personal_sort } else { settings.sort })
    }

    /// La liste déplie ses dossiers sur place, sauf dans la corbeille et les résultats d'une recherche.
    pub fn unfolds(&self) -> bool {
        self.view == View::List && self.folder().is_some() && self.search.is_none()
    }

    /// Déplie ou replie un dossier de la liste.
    pub fn toggle_fold(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(path) = self.at(at).filter(|e| e.is_dir() && self.unfolds()).map(|e| e.path.clone()) else { return };
        if self.unfolded.remove(&path) {
            self.arrange(cx);
            cx.emit(Event::Selection);
        } else {
            self.unfolded.insert(path);
            self.load(cx);
        }
        self.watch(cx);
        cx.notify();
    }

    pub fn sort_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        // Dates et tailles se lisent d'abord par la plus grande.
        let first = matches!(key, SortKey::Modified | SortKey::Size);
        let descending = if self.sort.key == key { !self.sort.descending } else { first };
        self.sort = Sort { key, descending };
        let sort = self.sort;
        if self.view != View::Map {
            let personal = self.is_personal(cx);
            Settings::change(cx, |settings| {
                *(if personal { &mut settings.personal_sort } else { &mut settings.sort }) = sort;
            });
        }
        self.arrange(cx);
    }

    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        // Ce qui est choisi le reste d'une vue à l'autre.
        let chosen = self.chosen().into_iter().cloned().collect();
        self.view = view;
        self.picked = if view == View::Map { chosen } else { Vec::new() };
        self.sort = self.usual_sort(cx);
        self.unfolded.clear();
        self.arrange(cx);
        // La vue Espace se demande : les prochains onglets s'ouvrent dans la vue d'avant.
        if view != View::Map {
            Settings::change(cx, |settings| settings.view = view);
        }
        match view {
            View::Map if self.map.is_none() => self.scan_map(cx),
            View::Columns => {
                self.load(cx);
                self.load_child(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    // ---- Mesurer ----

    pub fn size_of(&self, entry: &Entry, cx: &App) -> Option<u64> {
        if entry.is_dir() { cx.global::<SizeCache>().0.get(&entry.path).copied() } else { Some(entry.size) }
    }

    /// Mesure un par un les dossiers dont la taille est inconnue.
    pub fn measure(&mut self, cx: &mut Context<Self>) {
        self.sizes_stop.stop();
        let known = &cx.global::<SizeCache>().0;
        let folders: Vec<PathBuf> = self
            .shown
            .iter()
            .map(|i| &self.entries[*i])
            .filter(|e| e.is_dir() && !e.link && !known.contains_key(&e.path))
            .map(|e| e.path.clone())
            .collect();
        if folders.is_empty() {
            return;
        }
        let stop = Stop::default();
        self.sizes_stop = stop.clone();
        self.measuring = true;
        let (send, receive) = async_channel::unbounded();
        std::thread::spawn({
            let stop = stop.clone();
            move || {
                for folder in folders {
                    let Some(node) = tailles::scan(&folder, 0, &stop, &AtomicU64::new(0)) else { return };
                    if send.send_blocking((folder, node.size)).is_err() {
                        return;
                    }
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(first) = receive.recv().await {
                let mut batch = vec![first];
                while let Ok(next) = receive.try_recv() {
                    batch.push(next);
                }
                let ok = this.update(cx, |this, cx| {
                    cx.global_mut::<SizeCache>().0.extend(batch);
                    if !stop.stopped() {
                        this.arrange(cx);
                        cx.emit(Event::Selection);
                    }
                });
                if ok.is_err() {
                    return stop.stop();
                }
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }
            let _ = this.update(cx, |this, cx| {
                if !stop.stopped() {
                    this.measuring = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn scan_map(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.folder().map(Path::to_path_buf) else { return };
        self.map_stop.stop();
        let (stop, seen) = (Stop::default(), Arc::new(AtomicU64::new(0)));
        (self.map_stop, self.map_seen, self.map_scanning) = (stop.clone(), seen.clone(), true);
        let (send, receive) = async_channel::bounded(1);
        std::thread::spawn({
            let stop = stop.clone();
            move || {
                let start = Instant::now();
                if let Some(survey) = tailles::survey(&dir, &stop, &seen) {
                    let _ = send.send_blocking((survey, start.elapsed()));
                }
            }
        });
        cx.spawn(async move |this, cx| {
            loop {
                let done = receive.try_recv();
                let waiting = matches!(done, Err(async_channel::TryRecvError::Empty));
                let ok = this.update(cx, |this, cx| {
                    if let Ok((survey, took)) = done
                        && !stop.stopped()
                    {
                        let sizes = survey.root.children.iter().filter(|n| n.kind == entree::Kind::Folder);
                        cx.global_mut::<SizeCache>().0.extend(sizes.map(|n| (n.path.clone(), n.size)));
                        match &mut this.map {
                            Some(map) => map.renew(survey, took),
                            None => this.map = Some(Map::new(survey, took, Settings::get(cx).shows_planets())),
                        }
                        if let (Some(map), Some(one)) = (&mut this.map, this.picked.last()) {
                            map.tree.reveal(&one.path, &map.survey.root);
                        }
                        this.map_scanning = false;
                        this.arrange(cx);
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    stop.stop();
                }
                if !waiting || stop.stopped() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(120)).await;
            }
        })
        .detach();
    }

    // ---- Filtrer et chercher ----

    fn on_filter(&mut self, _: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                let text = self.filter.read(cx).value();
                self.query = Query::parse(&text);
                if let Some(search) = self.search.take() {
                    // Le texte change : retour au dossier, filtré.
                    search.stop.stop();
                    self.entries.clear();
                    self.load(cx);
                }
                self.arrange(cx);
                self.cursor = None;
            }
            InputEvent::PressEnter { .. } => {
                self.search_below(cx);
                self.focus.focus(window, cx);
            }
            _ => {}
        }
    }

    /// Cherche dans ce dossier et tous ceux qu'il contient.
    pub fn search_below(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.folder().map(Path::to_path_buf) else { return };
        if self.query.is_empty() {
            return;
        }
        self.stop_work();
        self.generation += 1;
        self.loading = false;
        let (stop, seen) = (Stop::default(), Arc::new(AtomicU64::new(0)));
        self.search = Some(Search { running: true, seen: seen.clone(), capped: false, stop: stop.clone() });
        self.entries.clear();
        self.selected.clear();
        self.arrange(cx);
        let (query, hidden) = (self.query.clone(), Settings::get(cx).hidden);
        let (send, receive) = async_channel::unbounded();
        std::thread::spawn({
            let stop = stop.clone();
            move || {
                recherche::search(&root, &query, hidden, &stop, &seen, &|batch| {
                    let _ = send.send_blocking(batch);
                })
            }
        });
        cx.spawn(async move |this, cx| {
            loop {
                let mut batch = Vec::new();
                let over = loop {
                    match receive.try_recv() {
                        Ok(found) => batch.extend(found),
                        Err(error) => break error == async_channel::TryRecvError::Closed,
                    }
                };
                let ok = this.update(cx, |this, cx| {
                    if stop.stopped() {
                        return;
                    }
                    let found = !batch.is_empty();
                    this.entries.extend(batch);
                    let capped = this.entries.len() >= MAX_RESULTS;
                    this.entries.truncate(MAX_RESULTS);
                    if let Some(search) = &mut this.search {
                        search.running = !over && !capped;
                        search.capped = capped;
                    }
                    if capped {
                        stop.stop();
                    }
                    if found {
                        this.arrange(cx);
                    }
                    cx.notify();
                });
                if over || ok.is_err() || stop.stopped() {
                    return stop.stop();
                }
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
        })
        .detach();
    }

    /// Efface le filtre ou la recherche ; sinon la sélection.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.filter.read(cx).value().is_empty() {
            self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
            self.query = Query::default();
            if self.search.take().inspect(|search| search.stop.stop()).is_some() {
                self.entries.clear();
                self.load(cx);
            }
            self.arrange(cx);
        } else {
            self.selected.clear();
            self.cursor = None;
            cx.emit(Event::Selection);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    // ---- Choisir ----

    pub fn at(&self, shown: usize) -> Option<&Entry> {
        self.shown.get(shown).and_then(|i| self.entries.get(*i))
    }

    /// Éléments choisis, dans l'ordre affiché.
    pub fn chosen(&self) -> Vec<&Entry> {
        let mut chosen: Vec<&Entry> = if self.in_space() {
            self.picked.iter().collect()
        } else {
            self.shown.iter().map(|i| &self.entries[*i]).collect()
        };
        // Un dossier choisi emporte déjà ce qu'il contient.
        chosen.retain(|e| {
            self.selected.contains(&e.path) && !e.path.ancestors().skip(1).any(|above| self.selected.contains(above))
        });
        chosen
    }

    /// Choisit un élément de la vue Espace, dans l'arborescence et sur la carte. `add` : avec les autres.
    pub fn pick(&mut self, path: &Path, add: bool, cx: &mut Context<Self>) {
        self.hit = true;
        if !add {
            self.selected.clear();
        }
        self.picked.retain(|entry| self.selected.contains(&entry.path));
        if self.selected.remove(path) {
            self.picked.retain(|entry| entry.path != path);
        } else if let Ok(entry) = Entry::from_path(path) {
            self.selected.insert(path.to_path_buf());
            self.picked.push(entry);
        }
        if let Some(map) = &mut self.map {
            map.tree.reveal(path, &map.survey.root);
        }
        cx.emit(Event::Selection);
        cx.notify();
    }

    /// Vide dans la corbeille : renommer, copier ou déplacer ses fichiers internes la casserait.
    pub fn chosen_paths(&self) -> Vec<PathBuf> {
        self.chosen().into_iter().filter(|e| e.origin.is_none()).map(|e| e.path.clone()).collect()
    }

    /// Choisis dans la corbeille : (place dans la corbeille, place d'origine).
    pub fn chosen_in_bin(&self) -> Vec<(PathBuf, PathBuf)> {
        self.chosen().into_iter().filter_map(|e| Some((e.path.clone(), e.origin.clone()?))).collect()
    }

    pub fn select_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if self.in_space() {
            self.selected.clear();
            return paths.iter().for_each(|path| self.pick(path, true, cx));
        }
        let visible: Vec<usize> = paths.iter().filter_map(|path| self.position(path)).collect();
        if visible.is_empty() {
            return;
        }
        self.selected = visible.iter().filter_map(|i| self.at(*i)).map(|e| e.path.clone()).collect();
        let first = visible.into_iter().min();
        self.anchor = first;
        self.set_cursor(first, cx);
    }

    fn set_cursor(&mut self, cursor: Option<usize>, cx: &mut Context<Self>) {
        self.cursor = cursor;
        if let Some(at) = cursor {
            let row = if self.view == View::Grid { at / self.columns.max(1) } else { at };
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        if self.view == View::Columns {
            self.load_child(cx);
        }
        cx.emit(Event::Selection);
        cx.notify();
    }

    pub fn click(&mut self, at: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        let Some(path) = self.at(at).map(|e| e.path.clone()) else { return };
        if modifiers.shift {
            self.select_range(at, modifiers.control);
        } else {
            if !modifiers.control {
                self.selected.clear();
            }
            if !self.selected.remove(&path) || !modifiers.control {
                self.selected.insert(path);
            }
            self.anchor = Some(at);
        }
        self.set_cursor(Some(at), cx);
    }

    fn select_range(&mut self, to: usize, add: bool) {
        let from = self.anchor.unwrap_or(0).min(self.shown.len().saturating_sub(1));
        if !add {
            self.selected.clear();
        }
        let range = from.min(to)..=from.max(to);
        self.selected.extend(self.shown[range].iter().map(|i| self.entries[*i].path.clone()));
    }

    /// Clic droit : garde une sélection qui contient déjà l'élément.
    pub fn click_right(&mut self, at: usize, cx: &mut Context<Self>) {
        self.hit = true;
        if self.at(at).is_some_and(|e| !self.selected.contains(&e.path)) {
            self.click(at, Modifiers::default(), cx);
        }
    }

    pub fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.in_space() {
            return self.step_in_tree(delta, extend, cx);
        }
        if self.shown.is_empty() {
            return;
        }
        let last = self.shown.len() - 1;
        let to = match self.cursor {
            Some(at) => at.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        if extend {
            self.anchor = self.anchor.or(self.cursor).or(Some(to));
            self.select_range(to, false);
            self.set_cursor(Some(to), cx);
        } else {
            self.click(to, Modifiers::default(), cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        // Tout choisir dans une arborescence n'a pas de sens clair, et la corbeille est à une touche.
        if self.in_space() {
            return;
        }
        self.selected = self.shown.iter().map(|i| self.entries[*i].path.clone()).collect();
        cx.emit(Event::Selection);
        cx.notify();
    }

    pub fn select_none(&mut self, cx: &mut Context<Self>) {
        self.selected.clear();
        cx.emit(Event::Selection);
        cx.notify();
    }

    fn load_child(&mut self, cx: &mut Context<Self>) {
        let folder = self.cursor.and_then(|c| self.at(c)).filter(|e| e.is_dir()).map(|e| e.path.clone());
        let Some(folder) = folder else {
            self.child = None;
            return;
        };
        let (hidden, sort) = (Settings::get(cx).hidden, self.sort);
        cx.spawn(async move |this, cx| {
            let entries = cx
                .background_spawn({
                    let folder = folder.clone();
                    async move {
                        let mut entries = entree::read_dir(&folder).unwrap_or_default();
                        entries.retain(|e| hidden || !e.hidden);
                        entries.sort_by(|a, b| entree::compare(a, b, sort, |e| e.size));
                        entries
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Le curseur a pu bouger pendant la lecture.
                if this.cursor.and_then(|c| this.at(c)).is_some_and(|e| e.path == folder) {
                    this.child = Some((folder, entries));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- Agir ----

    pub fn open(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.at(at).cloned() {
            self.open_entry(entry, window, cx);
        }
    }

    fn open_entry(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        if entry.origin.is_some() {
            // Comme dans Windows, rien ne s'ouvre depuis la corbeille : on regarde seulement.
            cx.emit(Event::Look);
        } else if entry.is_dir() {
            self.go(Place::Folder(entry.path), window, cx);
        } else if archives::opens(&entry.path) {
            cx.emit(Event::Run(Job::Unpack(entry.path)));
        } else {
            open_file(entry.path, cx);
        }
    }

    pub fn open_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        if self.place == Place::Bin && !chosen.is_empty() {
            return cx.emit(Event::Look);
        }
        if let [one] = chosen.as_slice() {
            let one = (*one).clone();
            return self.open_entry(one, window, cx);
        }
        let (folders, files): (Vec<_>, Vec<_>) = chosen.into_iter().cloned().partition(Entry::is_dir);
        folders.into_iter().for_each(|folder| cx.emit(Event::OpenTab(folder.path)));
        files.into_iter().for_each(|file| open_file(file.path, cx));
    }

    pub fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.chosen_paths();
        match paths.as_slice() {
            [] => {}
            [one] => self.rename_one(one.clone(), window, cx),
            _ => cx.emit(Event::RenameMany(paths)),
        }
    }

    fn rename_one(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // La carte n'a pas de lignes où écrire.
        if self.view == View::Map {
            return cx.emit(Event::RenameMany(vec![path]));
        }
        let name = folder_name(&path);
        let ext = if path.is_dir() { "" } else { entree::extension(&name) };
        let stem = if ext.is_empty() { name.len() } else { name.len() - ext.len() - 1 };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..stem, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_rename(window, cx);
            }
        });
        self.renaming = Some((path, input, subscription));
        cx.notify();
    }

    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, input, _)) = self.renaming.take() else { return };
        let name = input.read(cx).value().to_string();
        match renommage::plan(std::slice::from_ref(&path), &[name]) {
            Ok(moves) if moves.is_empty() => {}
            Ok(moves) => cx.emit(Event::Run(Job::Rename(moves))),
            Err(problems) => cx.emit(Event::Failed(problems.into_iter().map(|p| p.1).collect())),
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was = self.renaming.take().is_some();
        if was {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was
    }

    pub fn drop_here(&mut self, paths: &[PathBuf], dest: PathBuf, window: &Window, cx: &mut Context<Self>) {
        let keys = window.modifiers();
        let copy = if keys.control {
            Some(true)
        } else if keys.shift {
            Some(false)
        } else {
            None
        };
        cx.emit(Event::Drop { paths: paths.to_vec(), dest, copy });
    }

    /// Taper une lettre dans la liste commence un filtre.
    pub fn type_to_filter(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Un nom en cours d'écriture reçoit ses lettres lui-même.
        if !self.focus.is_focused(window) {
            return;
        }
        let keys = &event.keystroke.modifiers;
        let typed =
            event.keystroke.key_char.as_deref().filter(|c| !c.trim().is_empty() && !c.starts_with(char::is_control));
        // AltGr arrive comme Ctrl+Alt et doit rester utilisable.
        let shortcut = keys.platform || keys.control != keys.alt;
        let (Some(typed), false, false) = (typed, shortcut, self.place == Place::Home) else { return };
        self.filter.update(cx, |filter, cx| {
            filter.focus(window, cx);
            filter.insert(typed.to_string(), window, cx);
        });
        cx.stop_propagation();
    }

    pub fn filtering(&self) -> bool {
        !self.query.is_empty()
    }

    pub fn search_seen(&self) -> u64 {
        self.search.as_ref().map_or(0, |search| search.seen.load(Relaxed))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.stop_work();
    }
}

/// Range chaque dossier déplié au-dessus de son contenu. `sorted` est déjà filtré et trié.
fn nest(sorted: &[usize], entries: &[Entry], dir: &Path, unfolded: &HashSet<PathBuf>) -> Vec<usize> {
    let mut inside: HashMap<&Path, Vec<usize>> = HashMap::new();
    for &i in sorted {
        inside.entry(entries[i].path.parent().unwrap_or(dir)).or_default().push(i);
    }
    let mut nested = Vec::with_capacity(sorted.len());
    let mut next = inside.remove(dir).unwrap_or_default();
    next.reverse();
    while let Some(i) = next.pop() {
        nested.push(i);
        if unfolded.contains(&entries[i].path) {
            next.extend(inside.remove(entries[i].path.as_path()).into_iter().flatten().rev());
        }
    }
    nested
}

/// Ouvre sans figer la fenêtre, même si l'application met du temps à répondre.
pub fn open_file(path: PathBuf, cx: &mut Context<Browser>) {
    cx.spawn(async move |this, cx| {
        let name = folder_name(&path);
        if let Err(error) = cx.background_spawn(async move { win::open(&path) }).await {
            let _ = this.update(cx, |_, cx| cx.emit(Event::Failed(format!("« {name} » ne s’ouvre pas : {error}"))));
        }
    })
    .detach();
}

/// Ouvre depuis un endroit qui n'a pas d'onglet où signaler l'échec.
pub fn open_path(path: PathBuf, cx: &mut App) {
    cx.background_spawn(async move { win::open(&path) }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn unfolded_folders_sit_above_their_content() {
        let dir = std::env::temp_dir().join(format!("ariane-plis-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a").join("b")).unwrap();
        std::fs::write(dir.join("a").join("b").join("c.txt"), b"").unwrap();
        std::fs::write(dir.join("z.txt"), b"").unwrap();
        let (a, b) = (dir.join("a"), dir.join("a").join("b"));
        let entries: Vec<Entry> = [&dir, &a, &b].into_iter().flat_map(|d| entree::read_dir(d).unwrap()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut sorted: Vec<usize> = (0..entries.len()).collect();
        sorted.sort_by(|x, y| entries[*x].name.cmp(&entries[*y].name));
        let names = |open: &[&PathBuf]| -> Vec<&str> {
            let open = open.iter().map(|path| path.to_path_buf()).collect();
            nest(&sorted, &entries, &dir, &open).into_iter().map(|i| entries[i].name.as_str()).collect()
        };
        assert_eq!(names(&[]), ["a", "z.txt"]);
        assert_eq!(names(&[&a]), ["a", "b", "z.txt"]);
        assert_eq!(names(&[&a, &b]), ["a", "b", "c.txt", "z.txt"]);
        // Replier le dossier du dessus cache tout ce qu'il contient.
        assert_eq!(names(&[&b]), ["a", "z.txt"]);
    }
}
