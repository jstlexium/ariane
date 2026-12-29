//! Tout ce qu'Ariane sait faire sans interface : lire, trier, chercher, renommer, copier, annuler.

pub mod archives;
pub mod astres;
pub mod doublons;
pub mod entree;
pub mod fil;
pub mod git;
pub mod menage;
pub mod ops;
pub mod recherche;
pub mod relief;
pub mod renommage;
pub mod requete;
pub mod tailles;
pub mod visites;
pub mod win;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Jeton d'arrêt partagé entre l'interface et un travail de fond.
#[derive(Clone, Default, Debug)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Lettre sans accent ni majuscule, pour comparer comme un humain.
pub fn fold(c: char) -> char {
    nucleo_matcher::chars::to_lower_case(nucleo_matcher::chars::normalize(c))
}

pub fn fold_str(s: &str) -> String {
    s.chars().map(fold).collect()
}

/// Crée une jonction, pour les essais.
#[cfg(test)]
fn junction(target: impl AsRef<std::path::Path>, link: impl AsRef<std::path::Path>) -> std::io::Result<()> {
    let mut command = std::process::Command::new("cmd");
    let made = command
        .args(["/c", "mklink", "/J"])
        .args([link.as_ref(), target.as_ref()].map(|p| p.to_string_lossy().replace('/', "\\")))
        .output()?;
    if made.status.success() { Ok(()) } else { Err(std::io::Error::other("mklink")) }
}
