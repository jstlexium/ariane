//! Le petit langage de recherche : `rapport type:document taille:>10mo date:<7j contenu:budget`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::entree::{Entry, Kind};
use crate::{fold, fold_str};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// Morceaux de nom, tous exigés. `*` et `?` servent de jokers.
    pub terms: Vec<String>,
    pub exts: Vec<String>,
    pub kinds: Vec<Kind>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Modifié il y a moins de…
    pub newer_than: Option<Duration>,
    /// Modifié il y a plus de…
    pub older_than: Option<Duration>,
    pub content: Option<String>,
}

impl Query {
    pub fn parse(text: &str) -> Query {
        let mut query = Query::default();
        for word in words(text) {
            let known = word.split_once(':').is_some_and(|(key, value)| query.filter(&fold_str(key), value));
            if !known {
                query.terms.push(fold_str(&word));
            }
        }
        query
    }

    /// Faux si le filtre est inconnu ou illisible : le mot est alors cherché tel quel.
    fn filter(&mut self, key: &str, value: &str) -> bool {
        if value.is_empty() {
            return false;
        }
        match key {
            "ext" => self.exts.extend(value.split(',').map(|e| e.trim_start_matches('.').to_lowercase())),
            "type" => {
                let kinds: Vec<Kind> = value.split(',').filter_map(kind).collect();
                if kinds.is_empty() {
                    return false;
                }
                self.kinds.extend(kinds);
            }
            "taille" | "size" => match (value.strip_prefix('<'), size(value.trim_start_matches(['<', '>', '=']))) {
                (Some(_), Some(bytes)) => self.max_size = Some(bytes),
                (None, Some(bytes)) => self.min_size = Some(bytes),
                _ => return false,
            },
            "date" => match (value.strip_prefix('>'), duration(value.trim_start_matches(['<', '>', '=']))) {
                (Some(_), Some(age)) => self.older_than = Some(age),
                (None, Some(age)) => self.newer_than = Some(age),
                _ => return false,
            },
            "contenu" | "content" => self.content = Some(value.to_string()),
            _ => return false,
        }
        true
    }

    pub fn is_empty(&self) -> bool {
        *self == Query::default()
    }

    /// Tout sauf le contenu, qui demande d'ouvrir le fichier.
    pub fn matches(&self, entry: &Entry, now: SystemTime) -> bool {
        if !self.kinds.is_empty() && !self.kinds.contains(&entry.kind) {
            return false;
        }
        if !self.exts.is_empty() && !self.exts.iter().any(|e| e.eq_ignore_ascii_case(entry.extension())) {
            return false;
        }
        if (self.min_size.is_some() || self.max_size.is_some() || self.content.is_some()) && entry.is_dir() {
            return false;
        }
        if self.min_size.is_some_and(|min| entry.size < min) || self.max_size.is_some_and(|max| entry.size > max) {
            return false;
        }
        if self.newer_than.is_some() || self.older_than.is_some() {
            // Une date dans le futur compte comme « à l'instant ».
            let Some(age) = entry.modified.map(|m| now.duration_since(m).unwrap_or_default()) else { return false };
            if self.newer_than.is_some_and(|max| age > max) || self.older_than.is_some_and(|min| age < min) {
                return false;
            }
        }
        if self.terms.is_empty() {
            return true;
        }
        let name = fold_str(&entry.name);
        self.terms
            .iter()
            .all(|term| if term.contains(['*', '?']) { wildcard(term, &name) } else { name.contains(term.as_str()) })
    }

    /// Cherche `contenu:` dans un fichier texte. Les fichiers en ligne ne sont jamais téléchargés.
    pub fn matches_content(&self, entry: &Entry) -> bool {
        const MAX: u64 = 16 * 1024 * 1024;
        let Some(needle) = &self.content else { return true };
        if entry.cloud || entry.link || entry.size == 0 || entry.size > MAX {
            return false;
        }
        text_contains(&entry.path, needle)
    }
}

fn text_contains(path: &Path, needle: &str) -> bool {
    let Ok(bytes) = std::fs::read(path) else { return false };
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return false;
    }
    let needle = fold_str(needle);
    String::from_utf8_lossy(&bytes).lines().any(|line| fold_str(line).contains(&needle))
}

/// Mots séparés par des espaces ; les guillemets gardent les espaces.
fn words(text: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => words.push(String::new()),
            c => words.last_mut().unwrap().push(c),
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

fn kind(name: &str) -> Option<Kind> {
    let name = fold_str(name);
    let name = name.trim_end_matches('s');
    Some(match name {
        "dossier" | "folder" => Kind::Folder,
        "image" | "photo" => Kind::Image,
        "video" | "film" => Kind::Video,
        "audio" | "musique" | "son" => Kind::Audio,
        "document" | "doc" | "texte" => Kind::Document,
        "code" => Kind::Code,
        "archive" | "zip" => Kind::Archive,
        "app" | "application" => Kind::App,
        "autre" => Kind::Other,
        _ => return None,
    })
}

fn number_and_unit(text: &str) -> Option<(f64, String)> {
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').unwrap_or(text.len());
    Some((text[..split].replace(',', ".").parse().ok()?, fold_str(&text[split..])))
}

fn size(text: &str) -> Option<u64> {
    let (value, unit) = number_and_unit(text)?;
    let factor = match unit.as_str() {
        "" | "o" | "b" => 1u64,
        "k" | "ko" | "kb" => 1 << 10,
        "m" | "mo" | "mb" => 1 << 20,
        "g" | "go" | "gb" => 1 << 30,
        "t" | "to" | "tb" => 1 << 40,
        _ => return None,
    };
    Some((value * factor as f64) as u64)
}

fn duration(text: &str) -> Option<Duration> {
    let (value, unit) = number_and_unit(text)?;
    let seconds = match unit.as_str() {
        "min" => 60.,
        "h" => 3600.,
        "" | "j" | "d" => 86_400.,
        "s" | "sem" | "w" => 7. * 86_400.,
        "m" | "mois" => 30. * 86_400.,
        "a" | "an" | "ans" | "y" => 365. * 86_400.,
        _ => return None,
    };
    Duration::try_from_secs_f64(value * seconds).ok()
}

/// Le motif doit couvrir tout le nom, comme `*.png`.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (pattern, text): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut p, mut t, mut star) = (0, 0, None);
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || fold(c) == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    p = at + 1;
                    t = from + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, size: u64, days_old: u64, now: SystemTime) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            kind: Kind::of_extension(crate::entree::extension(name)),
            size,
            modified: Some(now - Duration::from_secs(days_old * 86_400)),
            created: None,
            hidden: false,
            link: false,
            cloud: false,
            origin: None,
        }
    }

    #[test]
    fn filters_combine() {
        let now = SystemTime::now();
        let photo = entry("Été à Nice.PNG", 20 << 20, 3, now);
        let yes = |text: &str| assert!(Query::parse(text).matches(&photo, now), "{text}");
        let no = |text: &str| assert!(!Query::parse(text).matches(&photo, now), "{text}");
        yes("");
        yes("ete nice");
        yes("\"à nice\"");
        yes("*.png");
        yes("type:images taille:>10mo date:<7j ext:jpg,png");
        no("type:video");
        no("taille:<10mo");
        no("date:>1sem");
        no("nice.pn?g");
        // Un filtre illisible redevient un mot cherché.
        assert_eq!(Query::parse("taille:gros").terms, ["taille:gros"]);
    }

    #[test]
    fn content_search_skips_binaries() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("a.txt");
        std::fs::write(&text, "Le Budget de l'été").unwrap();
        let binary = dir.path().join("b.bin");
        std::fs::write(&binary, b"\0budget").unwrap();
        let query = Query::parse("contenu:ÉTÉ");
        assert!(query.matches_content(&Entry::from_path(&text).unwrap()));
        assert!(!Query::parse("contenu:budget").matches_content(&Entry::from_path(&binary).unwrap()));
    }
}
