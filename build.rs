//! Donne à l'exécutable son icône, reprise par Windows et par la fenêtre, et sa fiche « Détails ».

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "Ariane")
        .set("FileDescription", "Ariane")
        .compile()
        .expect("les ressources Windows de l'exécutable n'ont pas pu être compilées");
}
