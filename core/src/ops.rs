//! Le moteur : toute modification du disque passe ici, sans jamais écraser en silence,
//! et rend les étapes qui permettent de revenir en arrière.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Stop, archives, doublons, win};

/// Une chose faite, avec ce qu'il faut pour la défaire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    Moved { from: PathBuf, to: PathBuf },
    Created { path: PathBuf, stamp: Stamp },
    Trashed { path: PathBuf, in_bin: PathBuf },
}

impl Step {
    /// Tous les chemins touchés, hors corbeille.
    pub fn paths(&self) -> Vec<PathBuf> {
        match self {
            Step::Moved { from, to } => vec![from.clone(), to.clone()],
            Step::Created { path, .. } | Step::Trashed { path, .. } => vec![path.clone()],
        }
    }

    /// Ce qui se trouve maintenant à une nouvelle place.
    pub fn arrival(&self) -> Option<&Path> {
        match self {
            Step::Moved { to: path, .. } | Step::Created { path, .. } => Some(path),
            Step::Trashed { .. } => None,
        }
    }
}

/// Empreinte rapide d'une création : si elle a changé, on ne la défait pas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    files: u64,
    bytes: u64,
    newest: u64,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> Stamp {
        let mut stamp = Stamp::default();
        stamp.add(path);
        stamp
    }

    fn add(&mut self, path: &Path) {
        let Ok(meta) = path.symlink_metadata() else { return };
        if meta.is_dir() {
            for child in std::fs::read_dir(path).into_iter().flatten().flatten() {
                self.files += 1;
                self.add(&child.path());
            }
            return;
        }
        self.files += 1;
        self.bytes += meta.len();
        let modified = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        self.newest = self.newest.max(modified.as_millis() as u64);
    }
}

/// Que faire quand le nom est déjà pris à l'arrivée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    Skip,
    KeepBoth,
    /// L'ancien part à la corbeille ; deux dossiers sont fusionnés.
    Replace,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        clash: Clash,
    },
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        clash: Clash,
    },
    Trash(Vec<PathBuf>),
    /// Suppression définitive.
    Erase(Vec<PathBuf>),
    /// Hors de la corbeille : (place dans la corbeille, place d'origine).
    Restore(Vec<(PathBuf, PathBuf)>),
    /// Suppression définitive de ce qui est déjà dans la corbeille, mêmes paires.
    Purge(Vec<(PathBuf, PathBuf)>),
    /// Plan issu de [`crate::renommage::plan`].
    Rename(Vec<(PathBuf, PathBuf)>),
    NewFolder(PathBuf),
    NewFile(PathBuf),
    /// Chaque archive dans un dossier neuf à côté d'elle, avec WinRAR.
    Extract(Vec<PathBuf>),
    /// `to` est l'archive à créer, avec WinRAR.
    Zip {
        sources: Vec<PathBuf>,
        to: PathBuf,
    },
    /// Déplie une archive dans les données d'Ariane, pour y entrer.
    Unpack(PathBuf),
    Undo {
        label: String,
        steps: Vec<Step>,
    },
}

impl Job {
    pub fn label(&self) -> String {
        let some = |paths: &[PathBuf]| match paths {
            [one] => format!("« {} »", name(one)),
            many => format!("{} éléments", many.len()),
        };
        let origins = |items: &[(PathBuf, PathBuf)]| items.iter().map(|item| item.1.clone()).collect::<Vec<_>>();
        match self {
            Job::Copy { sources, dest, .. } => format!("Copier {} vers {}", some(sources), name(dest)),
            Job::Move { sources, dest, .. } => format!("Déplacer {} vers {}", some(sources), name(dest)),
            Job::Trash(paths) => format!("Mettre {} à la corbeille", some(paths)),
            Job::Erase(paths) => format!("Supprimer définitivement {}", some(paths)),
            Job::Restore(items) => format!("Restaurer {}", some(&origins(items))),
            Job::Purge(items) => format!("Supprimer définitivement {}", some(&origins(items))),
            Job::Rename(moves) => match moves.as_slice() {
                [(from, to)] => format!("Renommer « {} » en « {} »", name(from), name(to)),
                many => format!("Renommer {} éléments", many.len()),
            },
            Job::NewFolder(path) => format!("Créer le dossier « {} »", name(path)),
            Job::NewFile(path) => format!("Créer « {} »", name(path)),
            Job::Extract(archives) => format!("Extraire {}", some(archives)),
            Job::Unpack(archive) => format!("Ouvrir « {} »", name(archive)),
            Job::Zip { sources, to } => format!("Compresser {} dans « {} »", some(sources), name(to)),
            Job::Undo { label, .. } => label.clone(),
        }
    }

    /// Éléments qui vont quitter leur place.
    pub fn leaving(&self) -> Vec<PathBuf> {
        match self {
            Job::Move { sources: paths, .. } | Job::Trash(paths) | Job::Erase(paths) => paths.clone(),
            Job::Rename(pairs) | Job::Restore(pairs) | Job::Purge(pairs) => {
                pairs.iter().map(|(from, _)| from.clone()).collect()
            }
            Job::Undo { steps, .. } => steps.iter().filter_map(|step| step.arrival().map(Path::to_path_buf)).collect(),
            Job::Copy { .. }
            | Job::NewFolder(_)
            | Job::NewFile(_)
            | Job::Extract(_)
            | Job::Unpack(_)
            | Job::Zip { .. } => Vec::new(),
        }
    }

    /// Ce que ce travail changerait dans une archive ouverte : le changement n'arriverait jamais dans l'archive.
    fn inside_archive(&self) -> Option<PathBuf> {
        let arriving = match self {
            Job::Copy { dest: path, .. }
            | Job::Move { dest: path, .. }
            | Job::NewFolder(path)
            | Job::NewFile(path)
            | Job::Zip { to: path, .. } => std::slice::from_ref(path),
            Job::Extract(paths) => paths,
            _ => &[],
        };
        self.leaving().iter().chain(arriving).find(|path| archives::inside(path)).cloned()
    }
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Suivi partagé avec l'interface : avancement, pause, arrêt.
#[derive(Default, Debug)]
pub struct Control {
    pub stop: Stop,
    pub paused: AtomicBool,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub current: Mutex<String>,
}

#[derive(Default, Debug)]
pub struct Report {
    pub steps: Vec<Step>,
    /// Étapes qu'une annulation n'a pas pu défaire : à garder pour un nouvel essai.
    pub left: Vec<Step>,
    pub errors: Vec<(PathBuf, String)>,
    pub stopped: bool,
}

/// Éléments dont le nom est déjà pris dans `dest`.
pub fn clashes(sources: &[PathBuf], dest: &Path) -> Vec<PathBuf> {
    sources
        .iter()
        .filter_map(|source| {
            let target = dest.join(source.file_name()?);
            (!same(source, &target) && exists(&target)).then_some(target)
        })
        .collect()
}

/// `verify` relit chaque copie et compare son empreinte BLAKE3 à l'original.
pub fn run(job: &Job, verify: bool, control: &Control) -> Report {
    let mut worker = Worker { control, verify, report: Report::default(), copied: Vec::new() };
    if let Some(path) = job.inside_archive() {
        let refusal = "Une archive ouverte ne se modifie pas : extrais-la d’abord dans un dossier";
        worker.report.errors.push((path, refusal.into()));
        return worker.report;
    }
    match job {
        Job::Copy { sources, dest, clash } => worker.transfer_all(sources, dest, *clash, false),
        Job::Move { sources, dest, clash } => worker.transfer_all(sources, dest, *clash, true),
        Job::Trash(paths) => worker.each(paths, |path| path, |worker, path| worker.trash(path)),
        Job::Erase(paths) => worker.each(
            paths,
            |path| path,
            |worker, path| {
                if let Err(error) = readable(path).and_then(|()| erase(path)) {
                    worker.fail(path, error);
                }
            },
        ),
        Job::Restore(items) => worker.each(
            items,
            |(_, origin)| origin,
            |worker, (in_bin, origin)| {
                // La place a pu être reprise : on garde les deux.
                let to = free_name(origin);
                match win::restore(in_bin, &to) {
                    Ok(()) => worker.created(&to),
                    Err(error) => worker.fail(origin, error),
                }
            },
        ),
        Job::Purge(items) => worker.each(
            items,
            |(_, origin)| origin,
            |worker, (in_bin, origin)| match erase(in_bin) {
                Ok(()) => win::forget_sheet(in_bin),
                Err(error) => worker.fail(origin, error),
            },
        ),
        Job::Rename(moves) => worker.rename(moves),
        Job::NewFolder(path) => worker.create(path, |path| std::fs::create_dir(path)),
        Job::NewFile(path) => worker.create(path, |path| std::fs::File::create_new(path).map(drop)),
        Job::Extract(archives) => worker.each(archives, |path| path, |worker, path| worker.extract(path)),
        Job::Unpack(archive) => {
            worker.each(
                std::slice::from_ref(archive),
                |path| path,
                |worker, path| {
                    if let Err(error) = worker.unpack(path) {
                        worker.fail(path, error);
                    }
                },
            );
        }
        Job::Zip { sources, to } => {
            worker.each(std::slice::from_ref(to), |path| path, |worker, to| worker.zip(sources, to));
        }
        Job::Undo { steps, .. } => worker.undo(steps),
    }
    worker.report.stopped = control.stop.stopped();
    worker.report
}

struct Worker<'a> {
    control: &'a Control,
    verify: bool,
    report: Report,
    /// Fichiers copiés depuis le dernier `place`, avec leur taille et leur date avant la copie.
    copied: Vec<Copied>,
}

type Copied = (PathBuf, u64, Option<SystemTime>);

impl Worker<'_> {
    fn fail(&mut self, path: &Path, error: io::Error) {
        // Arrêt demandé : ce n'est pas une erreur à montrer.
        if !self.control.stop.stopped() {
            self.report.errors.push((path.into(), explain(path, &error)));
        }
    }

    /// Attend pendant une pause ; faux si l'utilisateur a tout arrêté.
    fn go_on(&self) -> bool {
        while self.control.paused.load(Relaxed) && !self.control.stop.stopped() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.control.stop.stopped()
    }

    fn each<T>(&mut self, items: &[T], path: impl Fn(&T) -> &PathBuf, mut act: impl FnMut(&mut Self, &T)) {
        self.control.total.store(items.len() as u64, Relaxed);
        for item in items {
            if !self.go_on() {
                return;
            }
            *self.control.current.lock().unwrap() = name(path(item));
            act(self, item);
            self.control.done.fetch_add(1, Relaxed);
        }
    }

    fn trash(&mut self, path: &Path) {
        match readable(path).and_then(|()| win::trash(path)) {
            Ok(in_bin) => self.report.steps.push(Step::Trashed { path: path.into(), in_bin }),
            Err(error) => self.fail(path, error),
        }
    }

    fn create(&mut self, path: &Path, make: impl Fn(&Path) -> io::Result<()>) {
        match make(path) {
            Ok(()) => self.created(path),
            Err(error) => self.fail(path, error),
        }
    }

    fn created(&mut self, path: &Path) {
        self.report.steps.push(Step::Created { path: path.into(), stamp: Stamp::of(path) });
    }

    fn extract(&mut self, archive: &Path) {
        let to = free_name(&archive.with_file_name(stem(archive)));
        let done = readable(archive).and_then(|()| std::fs::create_dir(&to)).and_then(|()| self.unrar(archive, &to));
        // Ce qui est sorti d'une archive abîmée reste ; un dossier vide n'apporte rien.
        if done.is_ok() || std::fs::remove_dir(&to).is_err() && exists(&to) {
            self.created(&to);
        }
        if let Err(error) = done {
            self.fail(archive, error);
        }
    }

    fn unrar(&self, archive: &Path, to: &Path) -> io::Result<()> {
        self.winrar(to, &["x".as_ref(), archive.as_os_str()])
    }

    fn unpack(&self, archive: &Path) -> io::Result<()> {
        readable(archive)?;
        let to = archives::place(archive)?;
        if exists(&to) {
            archives::touch(&to);
            return Ok(());
        }
        // Le vrai nom n'apparaît qu'une fois tout déplié.
        let part = to.with_file_name(format!("{}.part", std::process::id()));
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part)?;
        let done = self
            .unrar(archive, &part)
            .and_then(|()| archives::sign(archive, &part))
            .and_then(|()| win::move_file(&part, &to));
        if done.is_err() {
            let _ = std::fs::remove_dir_all(&part);
            let _ = to.parent().map(std::fs::remove_dir);
        }
        done
    }

    fn zip(&mut self, sources: &[PathBuf], to: &Path) {
        // WinRAR écrit à part : un arrêt ne laisse aucun reste sous le vrai nom.
        let part = free_name(&to.with_file_name(format!(".ariane-{}.part", std::process::id())));
        let done = sources.iter().try_for_each(|source| readable(source)).and_then(|()| {
            std::fs::create_dir(&part)?;
            // Par une liste : une grande sélection dépasserait la longueur d'une commande.
            let list: Vec<u8> = sources
                .iter()
                .flat_map(|source| source.as_os_str().encode_wide().chain([13, 10]))
                .flat_map(u16::to_le_bytes)
                .collect();
            std::fs::write(part.join("liste.txt"), list)?;
            let args = ["a", "-afzip", "-r0", "-ep1", "-scul", "a.zip", "@liste.txt"];
            self.winrar(&part, &args.map(OsStr::new))?;
            win::move_file(&part.join("a.zip"), to)
        });
        let _ = std::fs::remove_dir_all(&part);
        match done {
            Ok(()) => self.created(to),
            Err(error) => self.fail(to, error),
        }
    }

    /// `-cfg-` écarte le profil de l'utilisateur, qui peut par exemple effacer les originaux.
    /// `-inul` tait ses fenêtres d'erreur, qu'Ariane affiche déjà ; le mot de passe reste demandé.
    fn winrar(&self, dir: &Path, args: &[&OsStr]) -> io::Result<()> {
        let program = win::winrar().ok_or_else(|| io::Error::other("WinRAR n’est pas installé"))?;
        let mut child = std::process::Command::new(program)
            .args(&args[..1])
            .args(["-ibck", "-cfg-", "-inul"])
            .args(&args[1..])
            .current_dir(dir)
            .spawn()?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if self.control.stop.stopped() {
                child.kill()?;
                child.wait()?;
                return Err(io::Error::other("Arrêté"));
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        Err(io::Error::other(match status.code() {
            Some(0) => return Ok(()),
            Some(1) => "WinRAR a laissé des fichiers de côté".into(),
            Some(3 | 13) => "Archive abîmée ou illisible".into(),
            Some(5) => "Écriture impossible, le disque est peut-être plein".into(),
            Some(11) => "Mot de passe incorrect".into(),
            Some(255) => "Annulé dans WinRAR".into(),
            code => format!("WinRAR a échoué (code {})", code.unwrap_or(-1)),
        }))
    }

    fn rename(&mut self, moves: &[(PathBuf, PathBuf)]) {
        for (i, (from, to)) in moves.iter().enumerate() {
            if let Err(error) = readable(from).and_then(|()| win::move_file(from, to)) {
                self.fail(from, error);
                self.report.steps.clear();
                // Tout ou rien : on remet les noms déjà changés.
                for (from, to) in moves[..i].iter().rev() {
                    if let Err(error) = win::move_file(to, from) {
                        self.fail(to, error);
                        self.report.steps.push(Step::Moved { from: from.clone(), to: to.clone() });
                    }
                }
                self.report.steps.reverse();
                return;
            }
            self.report.steps.push(Step::Moved { from: from.clone(), to: to.clone() });
        }
    }

    fn transfer_all(&mut self, sources: &[PathBuf], dest: &Path, clash: Clash, moving: bool) {
        // Un déplacement sur le même disque ne copie rien : pas de total à calculer.
        let copied: Vec<_> = sources.iter().filter(|s| !moving || !same_volume(s, dest)).collect();
        let total = copied.iter().map(|source| Stamp::of(source).bytes).sum();
        self.control.total.store(total, Relaxed);
        if let Some(free) = win::free_space(dest).filter(|free| *free < total) {
            let missing = crate::entree::human_size(total - free);
            return self.fail(dest, io::Error::other(format!("Il manque {missing} d’espace libre")));
        }
        for source in sources {
            if !self.go_on() {
                return;
            }
            let Some(file_name) = source.file_name() else {
                self.fail(source, io::Error::other("Un disque entier ne peut pas être copié"));
                continue;
            };
            self.transfer(source, &dest.join(file_name), clash, moving);
        }
    }

    fn transfer(&mut self, from: &Path, to: &Path, clash: Clash, moving: bool) {
        if !self.go_on() {
            return;
        }
        *self.control.current.lock().unwrap() = name(from);
        if let Err(error) = readable(from) {
            return self.fail(from, error);
        }
        let mut to = to.to_path_buf();
        if same(from, &to) {
            if moving {
                return;
            }
            to = free_name(&to);
        } else if inside(&to, from) {
            return self.fail(from, io::Error::other("Un dossier ne peut pas aller dans lui-même"));
        } else if exists(&to) {
            match clash {
                Clash::Skip => return,
                Clash::KeepBoth => to = free_name(&to),
                Clash::Replace if plain_dir(from) && plain_dir(&to) => return self.merge(from, &to, moving),
                Clash::Replace => {
                    // Remplacer un dossier par le fichier qu'il contient détruirait la source.
                    if inside(from, &to) {
                        return self.fail(from, io::Error::other("La destination contient cet élément"));
                    }
                    if win::has_bin(&to) {
                        let before = self.report.steps.len();
                        self.trash(&to);
                        if self.report.steps.len() == before {
                            return;
                        }
                    } else {
                        return self.replace_without_bin(from, &to, moving);
                    }
                }
            }
        }
        self.place(from, &to, moving);
    }

    /// Sur une clé USB ou un partage : l'ancien n'est effacé qu'une fois le nouveau en place.
    fn replace_without_bin(&mut self, from: &Path, to: &Path, moving: bool) {
        let aside = free_name(&to.with_file_name(format!("{} (ancien)", name(to))));
        if let Err(error) = win::move_file(to, &aside) {
            return self.fail(to, error);
        }
        let outcome = if self.place(from, to, moving) { erase(&aside) } else { win::move_file(&aside, to) };
        if let Err(error) = outcome {
            self.fail(&aside, error);
        }
    }

    fn merge(&mut self, from: &Path, to: &Path, moving: bool) {
        match std::fs::read_dir(from) {
            Ok(children) => {
                for child in children.flatten() {
                    self.transfer(&child.path(), &to.join(child.file_name()), Clash::Replace, moving);
                }
                if moving {
                    // Ne réussit que si tout est parti.
                    let _ = std::fs::remove_dir(from);
                }
            }
            Err(error) => self.fail(from, error),
        }
    }

    /// `to` est libre. Vrai si l'élément y est entièrement arrivé.
    fn place(&mut self, from: &Path, to: &Path, moving: bool) -> bool {
        if moving {
            match win::move_file(from, to) {
                Ok(()) => {
                    self.report.steps.push(Step::Moved { from: from.into(), to: to.into() });
                    return true;
                }
                Err(error) if win::is_other_volume(&error) => {}
                Err(error) => {
                    self.fail(from, error);
                    return false;
                }
            }
        }
        self.copied.clear();
        let complete = self.copy_tree(from, to);
        if !complete {
            // On garde ce qui est arrivé : la source est intacte et « Annuler » nettoie.
            if exists(to) {
                self.created(to);
            }
            return false;
        }
        if moving {
            let (gone, outcome) = leave(from, &self.copied);
            if let Err(error) = outcome {
                self.fail(from, error);
            }
            // L'original en partie parti, l'arrivée est la seule copie complète : l'annulation ne doit pas la jeter.
            if gone {
                self.report.steps.push(Step::Moved { from: from.into(), to: to.into() });
            } else {
                self.created(to);
            }
        } else {
            self.created(to);
        }
        true
    }

    fn copy_tree(&mut self, from: &Path, to: &Path) -> bool {
        if !self.go_on() {
            return false;
        }
        let copied = readable(from).and_then(|()| from.symlink_metadata()).and_then(|meta| {
            if meta.is_symlink() {
                return Err(io::Error::other("Lien ou jonction : non copié"));
            }
            if !meta.is_dir() {
                self.copy_file(from, to)?;
                self.copied.push((from.into(), meta.len(), meta.modified().ok()));
                return Ok(true);
            }
            std::fs::create_dir(to)?;
            let mut complete = true;
            for child in std::fs::read_dir(from)? {
                let child = child?;
                complete &= self.copy_tree(&child.path(), &to.join(child.file_name()));
            }
            Ok(complete)
        });
        copied.unwrap_or_else(|error| {
            self.fail(from, error);
            false
        })
    }

    /// Écrit sous un nom provisoire puis renomme : jamais de fichier à moitié copié sous le vrai nom.
    fn copy_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        *self.control.current.lock().unwrap() = name(from);
        let part = to.with_file_name(format!(".ariane-{}-{}.part", std::process::id(), NEXT.fetch_add(1, Relaxed)));
        let before = self.control.done.load(Relaxed);
        let result = win::copy_file(from, &part, &mut |bytes| {
            self.control.done.store(before + bytes, Relaxed);
            self.go_on()
        })
        .and_then(|()| {
            if self.verify {
                let stop = &self.control.stop;
                if doublons::hash(from, None, stop)? != doublons::hash(&part, None, stop)? {
                    return Err(io::Error::other("La copie relue diffère de l’original"));
                }
            }
            win::move_file(&part, to)
        });
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    }

    /// Défait à rebours. Les étapes rendues sont l'inverse : les défaire à leur tour rétablit.
    fn undo(&mut self, steps: &[Step]) {
        for (at, step) in steps.iter().enumerate().rev() {
            if !self.go_on() {
                self.report.left.splice(..0, steps[..=at].iter().cloned());
                return;
            }
            let done = match step {
                Step::Moved { from, to } => {
                    if exists(from) && !same(from, to) {
                        self.fail(to, io::Error::other(format!("La place de « {} » est reprise", name(from))));
                        false
                    } else if let Some(Err(error)) = from.parent().map(std::fs::create_dir_all) {
                        self.fail(from, error);
                        false
                    } else {
                        self.place(to, from, true)
                    }
                }
                Step::Created { path, stamp } => {
                    if !exists(path) {
                        true
                    } else if Stamp::of(path) != *stamp {
                        self.fail(path, io::Error::other("Modifié depuis : laissé en place"));
                        false
                    } else if win::has_bin(path) {
                        let before = self.report.steps.len();
                        self.trash(path);
                        self.report.steps.len() > before
                    } else {
                        self.fail(path, io::Error::other("Pas de corbeille sur ce disque : laissé en place"));
                        false
                    }
                }
                Step::Trashed { path, in_bin } => match win::restore(in_bin, path) {
                    Ok(()) => {
                        self.created(path);
                        true
                    }
                    Err(error) => {
                        self.fail(path, error);
                        false
                    }
                },
            };
            if !done {
                self.report.left.insert(0, step.clone());
            }
        }
    }
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Vrai dossier, pas un lien vers un dossier.
fn plain_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
}

/// Même emplacement, à la casse près. Le parent est résolu pour voir à travers les jonctions.
fn same(a: &Path, b: &Path) -> bool {
    real(a) == real(b)
}

fn inside(path: &Path, folder: &Path) -> bool {
    real(path).starts_with(real(folder))
}

fn real(path: &Path) -> PathBuf {
    let resolved = match (path.parent().map(std::fs::canonicalize), path.file_name()) {
        (Some(Ok(parent)), Some(name)) => parent.join(name),
        _ => std::fs::canonicalize(path).unwrap_or_else(|_| path.into()),
    };
    resolved.to_string_lossy().to_lowercase().into()
}

fn same_volume(a: &Path, b: &Path) -> bool {
    real(a).components().next() == real(b).components().next()
}

/// Windows retire le point ou l'espace final d'un nom : « rapport. » désignerait « rapport ».
fn readable(path: &Path) -> io::Result<()> {
    use std::path::Component::Normal;
    let lost =
        path.components().any(|part| matches!(part, Normal(name) if name.to_string_lossy().ends_with(['.', ' '])));
    if lost {
        return Err(io::Error::other("Nom fini par un point ou une espace : Windows le confond avec un autre"));
    }
    Ok(())
}

/// Après une copie vers un autre disque, retire l'original sans toucher à ce qui est arrivé ou a changé entre-temps.
/// Rend vrai si quelque chose est parti.
fn leave(from: &Path, copied: &[Copied]) -> (bool, io::Result<()>) {
    let (mut gone, mut outcome) = (false, Ok(()));
    for (path, bytes, modified) in copied {
        let removed = path.symlink_metadata().and_then(|meta| {
            if (meta.len(), meta.modified().ok()) != (*bytes, *modified) {
                return Err(io::Error::other(format!("« {} » a changé pendant la copie : original gardé", name(path))));
            }
            std::fs::remove_file(path)
        });
        match removed {
            Ok(()) => gone = true,
            Err(error) => outcome = Err(error),
        }
    }
    // Ne réussit que sur des dossiers vides.
    fn prune(dir: &Path) -> io::Result<()> {
        for child in std::fs::read_dir(dir)?.flatten().filter(|child| plain_dir(&child.path())) {
            let _ = prune(&child.path());
        }
        std::fs::remove_dir(dir)
    }
    if plain_dir(from) {
        match prune(from) {
            Ok(()) => gone = true,
            Err(_) if outcome.is_ok() => {
                outcome = Err(io::Error::other("Des fichiers arrivés pendant la copie sont restés au départ"));
            }
            Err(_) => {}
        }
    }
    (gone, outcome)
}

/// Supprime pour de bon. Un lien est retiré sans toucher à sa cible.
fn erase(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else if meta.is_symlink() && path.is_dir() {
        std::fs::remove_dir(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// `photo.jpg` → `photo (2).jpg`, premier nom libre.
pub fn free_name(path: &Path) -> PathBuf {
    if !exists(path) {
        return path.into();
    }
    let full = name(path);
    let ext = if plain_dir(path) { "" } else { crate::entree::extension(&full) };
    let stem = if ext.is_empty() { full.as_str() } else { &full[..full.len() - ext.len() - 1] };
    (2..)
        .map(|n| {
            path.with_file_name(if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") })
        })
        .find(|candidate| !exists(candidate))
        .expect("il reste toujours un numéro")
}

/// Nom sans extension ; « sauvegarde.tar.gz » donne « sauvegarde ».
fn stem(path: &Path) -> String {
    let full = name(path);
    let ext = crate::entree::extension(&full);
    let stem = if ext.is_empty() { full.as_str() } else { &full[..full.len() - ext.len() - 1] };
    stem.strip_suffix(".tar").unwrap_or(stem).into()
}

/// Archive à créer pour ces éléments : le nom du seul choisi, sinon celui de leur dossier.
pub fn zip_name(sources: &[PathBuf]) -> Option<PathBuf> {
    let first = sources.first()?;
    let dir = first.parent()?;
    let base = match sources {
        [one] if plain_dir(one) => name(one),
        [one] => stem(one),
        _ => dir.file_name().map_or("Archive".into(), |name| name.to_string_lossy().into_owned()),
    };
    Some(free_name(&dir.join(format!("{base}.zip"))))
}

/// Message d'erreur utile, avec le nom de l'application qui bloque le fichier s'il y en a une.
fn explain(path: &Path, error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(5 | 32 | 33) => match win::lockers(path).as_slice() {
            [] if error.raw_os_error() == Some(5) => "Accès refusé par Windows".into(),
            [] => "Utilisé par une autre application".into(),
            apps => format!("Utilisé par {}", apps.join(", ")),
        },
        Some(2 | 3) => "Introuvable : déplacé ou supprimé entre-temps".into(),
        Some(80 | 183) => "Ce nom est déjà pris".into(),
        Some(112) => "Disque plein".into(),
        _ => error.to_string(),
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Sandbox(tempfile::TempDir);

    impl Sandbox {
        fn new(files: &[(&str, &str)]) -> Sandbox {
            let dir = tempfile::tempdir().unwrap();
            for (path, content) in files {
                let path = dir.path().join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            }
            Sandbox(dir)
        }
        fn at(&self, path: &str) -> PathBuf {
            self.0.path().join(path)
        }
        /// Tous les fichiers avec leur contenu : deux états égaux sont le même disque.
        fn state(&self) -> Vec<(String, String)> {
            fn walk(root: &Path, dir: &Path, found: &mut Vec<(String, String)>) {
                for item in fs::read_dir(dir).unwrap().flatten() {
                    let path = item.path();
                    let short = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    if path.is_dir() {
                        found.push((format!("{short}/"), String::new()));
                        walk(root, &path, found);
                    } else {
                        found.push((short, fs::read_to_string(&path).unwrap()));
                    }
                }
            }
            let mut found = Vec::new();
            walk(self.0.path(), self.0.path(), &mut found);
            found.sort();
            found
        }
    }

    fn go(job: Job) -> Report {
        run(&job, true, &Control::default())
    }

    fn undo(steps: &[Step]) -> Report {
        go(Job::Undo { label: "Annuler".into(), steps: steps.to_vec() })
    }

    /// Retire de la corbeille ce que l'essai y a laissé.
    fn clean(report: &Report) {
        for step in &report.steps {
            if let Step::Trashed { in_bin, .. } = step {
                let sheet = in_bin.with_file_name(name(in_bin).replacen("$R", "$I", 1));
                erase(in_bin).and_then(|()| fs::remove_file(sheet)).unwrap();
            }
        }
    }

    /// Fait, annule et rétablit : le disque doit repasser exactement par les mêmes états.
    fn round_trip(sandbox: &Sandbox, job: Job) {
        let before = sandbox.state();
        let done = go(job);
        assert!(done.errors.is_empty(), "{:?}", done.errors);
        let after = sandbox.state();
        assert_ne!(before, after);
        let undone = undo(&done.steps);
        assert!(undone.errors.is_empty(), "{:?}", undone.errors);
        assert_eq!(sandbox.state(), before);
        let redone = undo(&undone.steps);
        assert!(redone.errors.is_empty(), "{:?}", redone.errors);
        assert_eq!(sandbox.state(), after);
        clean(&redone);
    }

    #[test]
    fn the_bin_gives_back_or_erases() {
        let s = Sandbox::new(&[("a/un.txt", "1"), ("b.txt", "vieux"), ("c.txt", "c")]);
        let binned = |path: PathBuf| match go(Job::Trash(vec![path])).steps.remove(0) {
            Step::Trashed { path, in_bin } => (in_bin, path),
            step => panic!("{step:?}"),
        };
        let items = vec![binned(s.at("a")), binned(s.at("b.txt"))];
        // La place de « b.txt » est reprise : rien n'est écrasé.
        fs::write(s.at("b.txt"), "neuf").unwrap();
        let back = go(Job::Restore(items));
        assert!(back.errors.is_empty(), "{:?}", back.errors);
        assert_eq!(fs::read_to_string(s.at("a/un.txt")).unwrap(), "1");
        assert_eq!(fs::read_to_string(s.at("b.txt")).unwrap(), "neuf");
        assert_eq!(fs::read_to_string(s.at("b (2).txt")).unwrap(), "vieux");
        // Annuler la restauration remet à la corbeille.
        let undone = undo(&back.steps);
        assert!(undone.errors.is_empty() && !s.at("a").exists() && !s.at("b (2).txt").exists());
        clean(&undone);

        let (in_bin, origin) = binned(s.at("c.txt"));
        let sheet = in_bin.with_file_name(name(&in_bin).replacen("$R", "$I", 1));
        assert!(sheet.exists());
        let gone = go(Job::Purge(vec![(in_bin.clone(), origin)]));
        assert!(gone.errors.is_empty() && gone.steps.is_empty());
        assert!(!in_bin.exists() && !sheet.exists());
    }

    #[test]
    fn every_job_can_be_undone_and_redone() {
        let files = [("a/un.txt", "1"), ("a/sous/deux.txt", "2"), ("b/un.txt", "autre"), ("b/a/un.txt", "vieux")];
        let on = || Sandbox::new(&files);
        for clash in [Clash::KeepBoth, Clash::Replace] {
            let s = on();
            round_trip(&s, Job::Copy { sources: vec![s.at("a")], dest: s.at("b"), clash });
            let s = on();
            round_trip(&s, Job::Move { sources: vec![s.at("a/un.txt")], dest: s.at("b"), clash });
        }
        let s = on();
        round_trip(&s, Job::Trash(vec![s.at("a"), s.at("b/un.txt")]));
        let s = on();
        round_trip(&s, Job::NewFolder(s.at("neuf")));
        let s = on();
        round_trip(&s, Job::NewFile(s.at("neuf.txt")));
        let s = on();
        round_trip(&s, Job::Rename(vec![(s.at("a"), s.at("A tmp")), (s.at("b"), s.at("c"))]));
    }

    #[test]
    fn merging_move_undoes_into_a_removed_folder() {
        let s = Sandbox::new(&[("a/x.txt", "1"), ("a/y.txt", "2"), ("b/a/x.txt", "vieux")]);
        let before = s.state();
        let done = go(Job::Move { sources: vec![s.at("a")], dest: s.at("b"), clash: Clash::Replace });
        assert!(done.errors.is_empty() && !s.at("a").exists());
        assert_eq!(fs::read_to_string(s.at("b/a/x.txt")).unwrap(), "1");
        let undone = undo(&done.steps);
        assert!(undone.errors.is_empty());
        assert_eq!(s.state(), before);
        clean(&undone);
    }

    #[test]
    fn skip_and_same_folder() {
        let s = Sandbox::new(&[("a/x.txt", "1"), ("b/x.txt", "2")]);
        let before = s.state();
        assert_eq!(clashes(&[s.at("a/x.txt")], &s.at("b")), [s.at("b/x.txt")]);
        go(Job::Copy { sources: vec![s.at("a/x.txt")], dest: s.at("b"), clash: Clash::Skip });
        go(Job::Move { sources: vec![s.at("a/x.txt")], dest: s.at("A"), clash: Clash::Replace });
        assert_eq!(s.state(), before);
        assert!(clashes(&[s.at("a/x.txt")], &s.at("a")).is_empty());
        go(Job::Copy { sources: vec![s.at("a/x.txt")], dest: s.at("a"), clash: Clash::Replace });
        assert_eq!(fs::read_to_string(s.at("a/x (2).txt")).unwrap(), "1");
    }

    #[test]
    fn dangerous_requests_change_nothing() {
        let s = Sandbox::new(&[("a/x.txt", "1"), ("a/a/y.txt", "2")]);
        let before = s.state();
        // Dans lui-même, y compris à travers une jonction.
        crate::junction(s.at("a"), s.at("lien")).unwrap();
        for dest in ["a", "a/a", "lien/a"] {
            let report = go(Job::Copy { sources: vec![s.at("a")], dest: s.at(dest), clash: Clash::KeepBoth });
            assert_eq!(report.errors.len(), 1, "{dest}");
        }
        // Un fichier déplacé à la place du dossier qui le contient.
        let report = go(Job::Move { sources: vec![s.at("a/a")], dest: s.0.path().into(), clash: Clash::Replace });
        assert!(report.errors.is_empty() || s.at("a/a/y.txt").exists());
        fs::remove_dir(s.at("lien")).unwrap();
        undo(&report.steps);
        assert_eq!(s.state(), before);
    }

    #[test]
    fn erasing_a_junction_keeps_its_target() {
        let s = Sandbox::new(&[("a/x.txt", "1")]);
        crate::junction(s.at("a"), s.at("lien")).unwrap();
        assert!(go(Job::Erase(vec![s.at("lien")])).errors.is_empty());
        assert!(!exists(&s.at("lien")) && s.at("a/x.txt").exists());
    }

    #[test]
    fn undo_leaves_what_changed_since() {
        let s = Sandbox::new(&[("a/x.txt", "1"), ("b/z", "")]);
        let done = go(Job::Copy { sources: vec![s.at("a/x.txt")], dest: s.at("b"), clash: Clash::Skip });
        fs::write(s.at("b/x.txt"), "retouché").unwrap();
        assert_eq!(undo(&done.steps).errors.len(), 1);
        assert_eq!(fs::read_to_string(s.at("b/x.txt")).unwrap(), "retouché");
        let done = go(Job::Move { sources: vec![s.at("a/x.txt")], dest: s.0.path().into(), clash: Clash::Skip });
        fs::write(s.at("a/x.txt"), "place reprise").unwrap();
        assert_eq!(undo(&done.steps).errors.len(), 1);
        assert_eq!(fs::read_to_string(s.at("a/x.txt")).unwrap(), "place reprise");
    }

    #[test]
    fn leaving_a_disk_keeps_what_came_or_changed_meanwhile() {
        let s = Sandbox::new(&[("a/x.txt", "1"), ("a/sous/y.txt", "2"), ("a/vide/z.txt", "3"), ("b/w", "")]);
        let control = Control::default();
        let mut worker = Worker { control: &control, verify: false, report: Report::default(), copied: Vec::new() };
        assert!(worker.copy_tree(&s.at("a"), &s.at("b/a")));
        fs::write(s.at("a/sous/neuf.txt"), "arrivé pendant").unwrap();
        fs::write(s.at("a/x.txt"), "changé pendant").unwrap();
        let (gone, outcome) = leave(&s.at("a"), &worker.copied);
        assert!(gone && outcome.is_err());
        assert!(!exists(&s.at("a/sous/y.txt")) && !exists(&s.at("a/vide")));
        assert_eq!(fs::read_to_string(s.at("a/sous/neuf.txt")).unwrap(), "arrivé pendant");
        assert_eq!(fs::read_to_string(s.at("a/x.txt")).unwrap(), "changé pendant");

        let s = Sandbox::new(&[("a/x.txt", "1"), ("b/w", "")]);
        worker.copied.clear();
        assert!(worker.copy_tree(&s.at("a"), &s.at("b/a")));
        let (gone, outcome) = leave(&s.at("a"), &worker.copied);
        assert!(gone && outcome.is_ok() && !exists(&s.at("a")));
    }

    #[test]
    fn what_could_not_be_undone_is_kept() {
        let s = Sandbox::new(&[("a/x", "1"), ("a/y", "2"), ("b/z", "")]);
        let sources = vec![s.at("a/x"), s.at("a/y")];
        let done = go(Job::Move { sources, dest: s.at("b"), clash: Clash::Skip });
        fs::write(s.at("a/x"), "place reprise").unwrap();
        let undone = undo(&done.steps);
        assert_eq!((undone.left.as_slice(), undone.steps.len()), (&done.steps[..1], 1));
        let control = Control::default();
        control.stop.stop();
        let stopped = run(&Job::Undo { label: String::new(), steps: done.steps.clone() }, false, &control);
        assert_eq!(stopped.left, done.steps);
    }

    #[test]
    fn a_name_windows_would_misread_is_refused() {
        let s = Sandbox::new(&[("rapport", "1"), ("b/z", "")]);
        let before = s.state();
        let bad = PathBuf::from(format!("{}.", s.at("rapport").display()));
        for job in [
            Job::Erase(vec![bad.clone()]),
            Job::Trash(vec![bad.clone()]),
            Job::Move { sources: vec![bad.clone()], dest: s.at("b"), clash: Clash::Skip },
            Job::Rename(vec![(bad.clone(), s.at("c"))]),
        ] {
            assert_eq!(go(job).errors.len(), 1);
        }
        assert_eq!(s.state(), before);
    }

    #[test]
    fn stopped_copy_leaves_no_partial_file() {
        let s = Sandbox::new(&[("b/z", "")]);
        fs::write(s.at("gros"), vec![1u8; 30 << 20]).unwrap();
        let control = Control::default();
        control.paused.store(true, Relaxed);
        let job = Job::Copy { sources: vec![s.at("gros")], dest: s.at("b"), clash: Clash::Skip };
        std::thread::scope(|scope| {
            let running = scope.spawn(|| run(&job, false, &control));
            std::thread::sleep(Duration::from_millis(100));
            control.stop.stop();
            let report = running.join().unwrap();
            assert!(report.stopped && report.errors.is_empty());
        });
        assert_eq!(fs::read_dir(s.at("b")).unwrap().count(), 1);
    }

    #[test]
    fn failed_batch_rename_rolls_back_and_names_the_culprit() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = Sandbox::new(&[("a", "1"), ("b", "2")]);
        let before = s.state();
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(s.at("b")).unwrap();
        let report = go(Job::Rename(vec![(s.at("a"), s.at("c")), (s.at("b"), s.at("d"))]));
        assert!(report.errors[0].1.starts_with("Utilisé par"), "{:?}", report.errors);
        assert!(report.steps.is_empty());
        drop(held);
        assert_eq!(s.state(), before);
    }

    #[test]
    fn zip_then_extract_gives_the_same_files_and_undoes() {
        if win::winrar().is_none() {
            return;
        }
        let files = [("Été/ça 日本 🎉.txt", "a"), ("Été/vide/x.txt", "b"), ("@liste.txt", "c"), ("-tiret.txt", "d")];
        let sandbox = Sandbox::new(&files);
        let before = sandbox.state();
        let sources = vec![sandbox.at("Été"), sandbox.at("@liste.txt"), sandbox.at("-tiret.txt")];
        let zipped = go(Job::Zip { sources, to: sandbox.at("tout.zip") });
        assert_eq!(zipped.errors, []);
        // Le nom est pris : l'extraction choisit un dossier neuf.
        fs::create_dir(sandbox.at("tout")).unwrap();
        let out = go(Job::Extract(vec![sandbox.at("tout.zip")]));
        assert_eq!(out.errors, []);
        for (path, content) in files {
            assert_eq!(fs::read_to_string(sandbox.at("tout (2)").join(path)).unwrap(), content);
        }
        assert_eq!(undo(&out.steps).errors, []);
        assert_eq!(undo(&zipped.steps).errors, []);
        fs::remove_dir(sandbox.at("tout")).unwrap();
        assert_eq!(sandbox.state(), before);
    }

    #[test]
    fn an_opened_archive_is_read_only_and_keeps_its_place() {
        if win::winrar().is_none() {
            return;
        }
        let sandbox = Sandbox::new(&[("Été/a.txt", "a")]);
        let zip = sandbox.at("Été.zip");
        assert_eq!(go(Job::Zip { sources: vec![sandbox.at("Été")], to: zip.clone() }).errors, []);
        let opened = go(Job::Unpack(zip.clone()));
        assert_eq!((opened.errors.len(), opened.steps.len()), (0, 0));
        let place = archives::place(&zip).unwrap();
        assert_eq!(fs::read_to_string(place.join("Été/a.txt")).unwrap(), "a");
        assert_eq!(archives::above(&place).as_deref(), Some(sandbox.0.path()));
        assert_eq!(archives::steps(&place.join("Été")).nth(2).as_deref(), Some(sandbox.0.path()));
        for job in [
            Job::Trash(vec![place.join("Été")]),
            Job::NewFile(place.join("b.txt")),
            Job::Copy { sources: vec![zip.clone()], dest: place.clone(), clash: Clash::KeepBoth },
        ] {
            assert_eq!(go(job).errors.len(), 1);
        }
        let out = Job::Copy { sources: vec![place.join("Été")], dest: sandbox.at("Été"), clash: Clash::KeepBoth };
        assert_eq!(go(out).errors, []);
        assert_eq!(fs::read_to_string(sandbox.at("Été/Été/a.txt")).unwrap(), "a");
        fs::remove_dir_all(place.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_broken_archive_is_reported_and_leaves_nothing() {
        if win::winrar().is_none() {
            return;
        }
        let sandbox = Sandbox::new(&[("casse.zip", "pas une archive")]);
        let before = sandbox.state();
        let report = go(Job::Extract(vec![sandbox.at("casse.zip")]));
        assert_eq!((report.errors.len(), report.steps.len()), (1, 0));
        assert_eq!(sandbox.state(), before);
    }

    #[test]
    fn a_zip_is_named_after_what_it_holds() {
        let sandbox = Sandbox::new(&[("v1.2/a.txt", ""), ("notes.tar.gz", "")]);
        let named = |paths: &[&str]| {
            let paths: Vec<_> = paths.iter().map(|path| sandbox.at(path)).collect();
            zip_name(&paths).unwrap()
        };
        assert_eq!(named(&["v1.2"]), sandbox.at("v1.2.zip"));
        assert_eq!(named(&["notes.tar.gz"]), sandbox.at("notes.zip"));
        assert_eq!(named(&["v1.2/a.txt", "v1.2/b.txt"]), sandbox.at("v1.2/v1.2.zip"));
        assert_eq!(zip_name(&[]), None);
    }
}
