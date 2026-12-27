//! Dossiers souvent et récemment ouverts, classés comme zoxide.

use std::path::{Path, PathBuf};

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use serde::{Deserialize, Serialize};

const MAX_TOTAL: f32 = 5000.;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Visit {
    pub path: PathBuf,
    pub rank: f32,
    pub last: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Visits(Vec<Visit>);

impl Visits {
    pub fn add(&mut self, path: &Path, now: u64) {
        match self.0.iter_mut().find(|v| v.path == path) {
            Some(visit) => {
                visit.rank += 1.;
                visit.last = now;
            }
            None => self.0.push(Visit { path: path.into(), rank: 1., last: now }),
        }
        let total: f32 = self.0.iter().map(|v| v.rank).sum();
        if total > MAX_TOTAL {
            for visit in &mut self.0 {
                visit.rank *= 0.9 * MAX_TOTAL / total;
            }
            self.0.retain(|v| v.rank >= 1.);
        }
    }

    pub fn best(&self, now: u64) -> Vec<&Path> {
        let mut visits: Vec<_> = self.0.iter().collect();
        visits.sort_by(|a, b| score(b, now).total_cmp(&score(a, now)));
        visits.into_iter().map(|v| v.path.as_path()).collect()
    }
}

fn score(visit: &Visit, now: u64) -> f32 {
    visit.rank
        * match now.saturating_sub(visit.last) {
            0..3_600 => 4.,
            3_600..86_400 => 2.,
            86_400..604_800 => 0.5,
            _ => 0.25,
        }
}

/// Indices de `items` qui ressemblent à `text`, le meilleur d'abord. À égalité, l'ordre reçu est gardé.
pub fn fuzzy<T: AsRef<str>>(text: &str, items: &[T]) -> Vec<usize> {
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(text, CaseMatching::Ignore, Normalization::Smart);
    let mut buffer = Vec::new();
    let mut found: Vec<(usize, u32)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| Some((i, pattern.score(Utf32Str::new(item.as_ref(), &mut buffer), &mut matcher)?)))
        .collect();
    found.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    found.into_iter().map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_and_frequent_first() {
        let mut visits = Visits::default();
        let now = 10_000_000;
        for _ in 0..5 {
            visits.add(Path::new("C:/vieux"), now - 700_000);
        }
        visits.add(Path::new("C:/neuf"), now);
        visits.add(Path::new("C:/neuf"), now);
        assert_eq!(visits.best(now), [Path::new("C:/neuf"), Path::new("C:/vieux")]);
    }

    #[test]
    fn fuzzy_finds_abbreviations() {
        let items = ["C:/Users/moi/Musique", "C:/Users/moi/Documents", "D:/Jeux"];
        assert_eq!(fuzzy("docu", &items), [1]);
        assert_eq!(fuzzy("modoc", &items)[0], 1);
        assert_eq!(fuzzy("", &items).len(), 3);
    }
}
