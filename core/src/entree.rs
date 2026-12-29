//! Une ligne de dossier : lecture, nature, tri.

use std::cmp::Ordering;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::{fold, win};

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const OFFLINE: u32 = 0x1000;
const RECALL_ON_OPEN: u32 = 0x4_0000;
const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Code,
    Archive,
    App,
    Other,
}

impl Kind {
    pub const FILES: [Kind; 8] =
        [Kind::Image, Kind::Video, Kind::Audio, Kind::Document, Kind::Code, Kind::Archive, Kind::App, Kind::Other];

    pub fn of_extension(ext: &str) -> Kind {
        match ext.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "heif" | "avif" | "tif"
            | "tiff" | "psd" | "raw" | "cr2" | "nef" | "arw" | "dng" | "xcf" | "kra" => Kind::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" | "3gp" | "m2ts" => {
                Kind::Video
            }
            "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma" | "aiff" | "mid" => Kind::Audio,
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx"
            | "odp" | "epub" | "log" => Kind::Document,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "kt" | "go"
            | "rb" | "php" | "swift" | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql"
            | "sh" | "ps1" | "bat" | "cmd" | "lua" | "vue" | "svelte" | "ini" | "cfg" | "conf" => Kind::Code,
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" | "bz2" | "iso" | "cab" | "jar" | "apk" => Kind::Archive,
            "exe" | "msi" | "lnk" | "appx" | "msix" | "url" => Kind::App,
            _ => Kind::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Folder => "Dossier",
            Kind::Image => "Image",
            Kind::Video => "Vidéo",
            Kind::Audio => "Audio",
            Kind::Document => "Document",
            Kind::Code => "Code",
            Kind::Archive => "Archive",
            Kind::App => "Application",
            Kind::Other => "Autre",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub hidden: bool,
    /// Lien symbolique ou jonction : jamais suivi par les parcours.
    pub link: bool,
    /// Fichier en ligne seulement (OneDrive) : l'ouvrir le téléchargerait.
    pub cloud: bool,
    /// Dans la corbeille seulement : où il était. `modified` est alors la date de suppression.
    pub origin: Option<PathBuf>,
}

impl Entry {
    pub fn from_path(path: &Path) -> std::io::Result<Entry> {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        Ok(Entry::build(name, path.to_path_buf(), &path.symlink_metadata()?))
    }

    fn build(name: String, path: PathBuf, meta: &std::fs::Metadata) -> Entry {
        let attributes = meta.file_attributes();
        let link = meta.file_type().is_symlink();
        // Un lien vers un dossier s'ouvre comme un dossier.
        let is_dir = if link { path.is_dir() } else { meta.is_dir() };
        Entry {
            kind: if is_dir { Kind::Folder } else { Kind::of_extension(extension(&name)) },
            size: if is_dir { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            created: meta.created().ok(),
            hidden: attributes & HIDDEN != 0,
            link,
            cloud: attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0,
            name,
            path,
            origin: None,
        }
    }

    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Folder
    }

    /// Le plus récent entre arrivé ici et modifié : un fichier copié garde sa vieille date de modification.
    pub fn date(&self) -> Option<SystemTime> {
        self.modified.max(self.created)
    }

    pub fn extension(&self) -> &str {
        if self.is_dir() { "" } else { extension(&self.name) }
    }
}

pub fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(0) | None => "",
        Some(dot) => &name[dot + 1..],
    }
}

/// Contenu d'un dossier. Les fichiers système protégés (caché + système) sont toujours omis,
/// comme dans l'Explorateur.
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in std::fs::read_dir(dir)? {
        // Windows fournit les métadonnées avec le nom : aucun accès disque de plus par fichier.
        let Ok(item) = item else { continue };
        let Ok(meta) = item.metadata() else { continue };
        if meta.file_attributes() & (HIDDEN | SYSTEM) == HIDDEN | SYSTEM {
            continue;
        }
        entries.push(Entry::build(item.file_name().to_string_lossy().into_owned(), item.path(), &meta));
    }
    Ok(entries)
}

/// Contenu de la corbeille, sous les noms d'origine. Un dossier y a déjà sa taille.
pub fn read_bin() -> std::io::Result<Vec<Entry>> {
    let entry = |one: win::Binned| {
        let name = one.origin.file_name()?.to_string_lossy().into_owned();
        let meta = one.in_bin.symlink_metadata().ok()?;
        Some(Entry {
            size: one.size,
            modified: Some(one.deleted),
            // Rien n'est tu ici : tout ce qui est montré sera effacé en la vidant.
            hidden: false,
            origin: Some(one.origin),
            ..Entry::build(name, one.in_bin, &meta)
        })
    };
    Ok(win::binned()?.into_iter().filter_map(entry).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortKey {
    Name,
    Modified,
    Kind,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort { key: SortKey::Name, descending: false }
    }
}

/// `size` donne la taille à comparer : les dossiers n'en ont une qu'une fois mesurés.
pub fn compare(a: &Entry, b: &Entry, sort: Sort, size: impl Fn(&Entry) -> u64) -> Ordering {
    let folders_first = b.is_dir().cmp(&a.is_dir());
    let by_key = match sort.key {
        SortKey::Name => natural(&a.name, &b.name),
        SortKey::Modified => a.date().cmp(&b.date()),
        SortKey::Kind => {
            // Images, vidéos et sons se suivent par nom ; les autres restent groupés par format : docx, pdf…
            let ext = |e: &Entry| match e.kind {
                Kind::Image | Kind::Video | Kind::Audio => String::new(),
                _ => e.extension().to_ascii_lowercase(),
            };
            a.kind.cmp(&b.kind).then_with(|| ext(a).cmp(&ext(b)))
        }
        SortKey::Size => size(a).cmp(&size(b)),
    };
    let by_key = if sort.descending { by_key.reverse() } else { by_key };
    // Par taille ou par date, les dossiers se mêlent aux fichiers : le plus gros ou le plus récent d'abord.
    if matches!(sort.key, SortKey::Size | SortKey::Modified) { by_key } else { folders_first.then(by_key) }
        .then_with(|| natural(&a.name, &b.name))
}

/// Ordre humain : « photo 2 » avant « photo 10 », sans tenir compte des accents ni des majuscules.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(d) = chars.next_if(char::is_ascii_digit) {
                        if d != '0' || !digits.is_empty() {
                            digits.push(d);
                        }
                    }
                    digits
                };
                let (x, y) = (number(&mut left), number(&mut right));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if order.is_ne() {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = fold(x).cmp(&fold(y));
                if order.is_ne() {
                    return order;
                }
                left.next();
                right.next();
            }
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["o", "Ko", "Mo", "Go", "To"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    // Un disque se compte en To : à un chiffre près, 40 Go disparaîtraient.
    let digits = if unit == 4 { 2 } else { usize::from(unit > 0 && value < 100.) };
    format!("{value:.digits$} {}", UNITS[unit]).replace('.', ",")
}

/// Date courte : l'heure pour aujourd'hui, sinon le jour.
pub fn human_date(time: SystemTime) -> String {
    let Ok(stamp) = jiff::Timestamp::try_from(time) else { return String::new() };
    let date = stamp.to_zoned_datetime(jiff::tz::TimeZone::system());
    let today = jiff::ZonedDateTime::now().date();
    if date.date() == today {
        return format!("Aujourd’hui {:02}:{:02}", date.hour(), date.minute());
    }
    if today.yesterday().is_ok_and(|yesterday| yesterday == date.date()) {
        return format!("Hier {:02}:{:02}", date.hour(), date.minute());
    }
    format!("{:02}/{:02}/{} {:02}:{:02}", date.day(), date.month(), date.year(), date.hour(), date.minute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_reads_numbers_and_ignores_accents() {
        let mut names = ["photo 10", "Photo 2", "étoile", "zèbre", "Eau", "photo 02"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["Eau", "étoile", "Photo 2", "photo 02", "photo 10", "zèbre"]);
    }

    #[test]
    fn extensions_and_sizes() {
        assert_eq!(extension("a.tar.gz"), "gz");
        assert_eq!(extension(".gitignore"), "");
        assert_eq!(human_size(0), "0 o");
        assert_eq!(human_size(1536), "1,5 Ko");
        assert_eq!(human_size(3 << 39), "1,50 To");
        assert_eq!(human_size(250 * 1024 * 1024), "250 Mo");
    }

    #[test]
    fn listing_keeps_folders_first() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), b"123").unwrap();
        std::fs::create_dir(dir.path().join("z")).unwrap();
        let mut entries = read_dir(dir.path()).unwrap();
        entries.sort_by(|a, b| compare(a, b, Sort::default(), |e| e.size));
        assert_eq!(entries[0].name, "z");
        assert_eq!((entries[1].kind, entries[1].size), (Kind::Image, 3));
    }

    #[test]
    fn newest_first_counts_arrival_and_mixes_folders() {
        let day = |n: u64| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n * 86_400));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("copie.png"), b"").unwrap();
        std::fs::write(dir.path().join("ancien.txt"), b"").unwrap();
        std::fs::create_dir(dir.path().join("dossier")).unwrap();
        let mut entries = read_dir(dir.path()).unwrap();
        for entry in &mut entries {
            (entry.created, entry.modified) = match entry.name.as_str() {
                "copie.png" => (day(9), day(1)),
                "dossier" => (day(5), day(6)),
                _ => (day(2), day(3)),
            };
        }
        entries.sort_by(|a, b| compare(a, b, Sort { key: SortKey::Modified, descending: true }, |e| e.size));
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["copie.png", "dossier", "ancien.txt"]);
    }

    #[test]
    fn by_kind_groups_folders_images_then_documents_by_name() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["c.docx", "b.DOCX", "a.pdf", "e.jpg", "d.png", "f.JPG"] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("z")).unwrap();
        let mut entries = read_dir(dir.path()).unwrap();
        entries.sort_by(|a, b| compare(a, b, Sort { key: SortKey::Kind, descending: false }, |e| e.size));
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["z", "d.png", "e.jpg", "f.JPG", "b.DOCX", "c.docx", "a.pdf"]);
    }
}
