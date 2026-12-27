//! Le fil : l'historique de tout ce qui a été fait, chaque nœud pouvant être défait.
//! Aussi, l'enregistrement sur disque des données d'Ariane.

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::ops::{Report, Step};

const MAX_KNOTS: usize = 300;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Knot {
    pub id: u64,
    pub time: u64,
    pub label: String,
    /// À défaire pour annuler, ou pour rétablir si `undone`. Vide : sans retour possible.
    pub steps: Vec<Step>,
    pub undone: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Fil {
    knots: Vec<Knot>,
}

impl Fil {
    /// Du plus ancien au plus récent.
    pub fn knots(&self) -> &[Knot] {
        &self.knots
    }

    pub fn get(&self, id: u64) -> Option<&Knot> {
        self.knots.iter().find(|knot| knot.id == id)
    }

    fn next_id(&self) -> u64 {
        self.knots.iter().map(|knot| knot.id).max().map_or(1, |id| id + 1)
    }

    pub fn record(&mut self, label: String, time: u64, steps: Vec<Step>) -> u64 {
        let id = self.next_id();
        self.knots.push(Knot { id, time, label, steps, undone: false });
        let extra = self.knots.len().saturating_sub(MAX_KNOTS);
        self.knots.drain(..extra);
        id
    }

    pub fn to_undo(&self) -> Option<&Knot> {
        self.knots.iter().rev().find(|knot| !knot.undone && !knot.steps.is_empty())
    }

    /// Le premier des nœuds annulés à la suite, tout au bout du fil.
    pub fn to_redo(&self) -> Option<&Knot> {
        self.knots.iter().rev().take_while(|knot| knot.undone).last().filter(|knot| !knot.steps.is_empty())
    }

    /// Après avoir défait ou rétabli un nœud. S'il ne l'est qu'en partie, il est coupé en deux :
    /// ce qui est fait, et ce qui reste à faire.
    pub fn flip(&mut self, id: u64, report: &Report) {
        let fresh = self.next_id();
        let Some(at) = self.knots.iter().position(|knot| knot.id == id) else { return };
        let knot = &mut self.knots[at];
        if report.left.is_empty() {
            knot.undone = !knot.undone;
            knot.steps = report.steps.clone();
            return;
        }
        knot.steps = report.left.clone();
        if !report.steps.is_empty() {
            let done = Knot { id: fresh, undone: !knot.undone, steps: report.steps.clone(), ..knot.clone() };
            // Dans le fil, ce qui est annulé vient après ce qui ne l'est pas.
            let place = if done.undone { at + 1 } else { at };
            self.knots.insert(place, done);
        }
    }
}

/// Dossier de données : `%LOCALAPPDATA%\Ariane`, ou `ARIANE_DONNEES` pour les essais.
pub fn data_dir() -> PathBuf {
    std::env::var_os("ARIANE_DONNEES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("Ariane"))
}

pub fn load<T: DeserializeOwned + Default>(file: &str) -> T {
    let path = data_dir().join(file);
    let Ok(text) = std::fs::read_to_string(&path) else { return T::default() };
    serde_json::from_str(&text).unwrap_or_else(|_| {
        // Illisible : on repart de zéro sans détruire l'original.
        let _ = std::fs::rename(&path, path.with_extension("illisible"));
        T::default()
    })
}

/// Écrit à côté puis remplace : une coupure ne laisse jamais un fichier à moitié écrit.
pub fn save<T: Serialize>(file: &str, value: &T) -> std::io::Result<()> {
    let path = data_dir().join(file);
    std::fs::create_dir_all(data_dir())?;
    let part = path.with_extension("part");
    std::fs::write(&part, serde_json::to_vec(value)?)?;
    std::fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str) -> Vec<Step> {
        vec![Step::Moved { from: name.into(), to: "x".into() }]
    }

    #[test]
    fn undo_and_redo_follow_the_thread() {
        let mut fil = Fil::default();
        let (a, b) = (fil.record("a".into(), 1, step("a")), fil.record("b".into(), 2, step("b")));
        fil.record("définitif".into(), 3, Vec::new());
        assert_eq!(fil.to_undo().unwrap().id, b);
        assert!(fil.to_redo().is_none());
        let done = Report { steps: step("inverse"), ..Default::default() };
        fil.flip(b, &done);
        assert_eq!(fil.to_undo().unwrap().id, a);
        // Le nœud définitif, plus récent, coupe la suite.
        assert!(fil.to_redo().is_none());

        let mut fil = Fil::default();
        let (a, b) = (fil.record("a".into(), 1, step("a")), fil.record("b".into(), 2, step("b")));
        fil.flip(b, &done);
        fil.flip(a, &done);
        assert_eq!(fil.to_redo().unwrap().id, a);
        assert_eq!(fil.to_redo().unwrap().steps, step("inverse"));
        // Un échec complet laisse le nœud annulable.
        fil.flip(a, &Report { left: step("inverse"), ..Default::default() });
        assert!(fil.get(a).unwrap().undone);

        // Une annulation partielle garde les deux moitiés.
        let mut fil = Fil::default();
        let a = fil.record("a".into(), 1, [step("un"), step("deux")].concat());
        fil.flip(a, &Report { steps: step("inverse"), left: step("un"), ..Default::default() });
        assert_eq!((fil.to_undo().unwrap().id, &fil.to_undo().unwrap().steps), (a, &step("un")));
        let half = fil.to_redo().unwrap().clone();
        assert_eq!(half.steps, step("inverse"));
        assert!(fil.record("b".into(), 2, step("b")) > half.id);
    }
}
