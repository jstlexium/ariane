<div align="center">

<img src="assets/logo.svg" width="112" alt="Logo : un dossier bleu dont la face est une planète, l'anneau en sort">

# Ariane

**L'explorateur de fichiers pour Windows où tout s'annule, et où l'on voit enfin ce qui remplit le disque.**

[![Télécharger](https://img.shields.io/badge/T%C3%A9l%C3%A9charger-4CC2FF?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/jstlexium/ariane/releases/latest/download/Ariane-installation.exe)
[![Notes de version](https://img.shields.io/badge/Notes_de_version-15191E?style=for-the-badge&logo=github&logoColor=white)](https://github.com/jstlexium/ariane/releases)

![Windows 10 et 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4)
![Rust](https://img.shields.io/badge/Rust-GPUI-CE422B?logo=rust)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)

<img src="assets/captures/espace.png" alt="La vue Espace : l'arborescence et les types de fichiers en haut, le disque en système solaire en bas" width="100%">

</div>

Ariane est écrit en Rust. Son nom vient du fil d'Ariane : on voit toujours d'où l'on vient, et on peut
revenir en arrière.

## Installation

1. Télécharge [**Ariane-installation.exe**](https://github.com/jstlexium/ariane/releases/latest/download/Ariane-installation.exe), ou
   [**Ariane.exe**](https://github.com/jstlexium/ariane/releases/latest/download/Ariane.exe) qui marche sans installation.
2. Lance-le. Il n'est pas signé : si SmartScreen le bloque, clique sur **Informations complémentaires**,
   puis **Exécuter quand même**.

Il faut Windows 10 (2004 ou plus récent) ou Windows 11, en 64 bits. Aucun droit administrateur n'est demandé.

Au premier lancement, quelques étapes règlent l'essentiel. Elles proposent d'ouvrir Ariane avec `Win+E` à la
place de l'Explorateur de Windows. Ce choix se change ensuite dans les paramètres, et le désactiver rend
`Win+E` à l'Explorateur. Le changement demande de relancer l'Explorateur ou de rouvrir la session. Tant qu'il est
actif, un petit processus d'Ariane démarre avec Windows et attend ce raccourci, sans écouter le clavier. Si tu
utilises l'exécutable seul, désactive-le avant de le déplacer ou de le supprimer.

![Les premiers pas : choisir d'ouvrir Ariane avec Win+E](assets/captures/premiers-pas.png)

## Ce qu'il fait

**Le fil, pour tout annuler.** Chaque action sur le disque (copier, déplacer, renommer, créer, mettre à
la corbeille) devient un nœud du fil. `Ctrl+Z` la défait, même après avoir fermé puis rouvert Ariane.
`Ctrl+J` montre tout le fil. Seules trois actions n'ont pas de retour, et elles le disent avant :
supprimer définitivement, vider la corbeille et remplacer un fichier sur un disque sans corbeille.

**L'espace, au sens propre.** « Analyser l'espace » (ou `Ctrl+4`) montre en haut l'arborescence triée par
taille et les types de fichiers, en bas le dossier en système solaire : il est le soleil, ce qu'il contient
ce sont des planètes à l'échelle, rayées aux couleurs de leurs types de fichiers. Un anneau signale au moins
10 000 fichiers, la ceinture d'astéroïdes réunit ce qui est trop petit. Double-cliquer sur une planète y
entre, cliquer sur le soleil remonte. Choisir d'un côté montre de l'autre, et un clic sur un type éteint
tous les autres. Pour un disque entier, une jauge autour du soleil montre la place utilisée sur sa taille totale.

« Masquer » ferme cette partie du bas. « Carte » remplace les planètes par une carte à la WinDirStat, où chaque fichier a une surface
proportionnelle à sa taille. « Plus gros fichiers » en donne la liste.

![La carte : chaque fichier a une surface proportionnelle à sa taille](assets/captures/carte.png)

**Le ménage.** `Ctrl+M` réunit ce qui peut partir, par familles : fichiers temporaires, rapports de
plantage, caches de navigateurs et de jeux, dossiers de compilation, réserves des outils de code, vieux
installateurs, dossiers vides. Chaque famille dit ce que sa disparition change. Seules les deux
premières sont cochées d'avance. Tout va à la corbeille, donc tout peut revenir.

![Le ménage : des familles à cocher, avec la place qu'elles prennent](assets/captures/menage.png)

**La corbeille.** Dans la barre de gauche : tous les disques réunis, avec le nom, le dossier d'origine et la date
de suppression de chaque élément. On y filtre, trie et regarde un fichier sans le sortir. « Restaurer » le remet à
sa place, à côté si elle est reprise, et `Ctrl+Z` défait la restauration. `Suppr` y efface pour de bon, après une
question. « Vider la corbeille » est aussi dans `Ctrl+K` et au clic droit.

**Trouver.** `Ctrl+K` va à un dossier, à un fichier ou lance une commande, avec les dossiers fréquents en
premier. Taper des lettres dans un dossier le filtre, puis cherche dans les sous-dossiers :

| Filtre | Exemple |
| --- | --- |
| Mots du nom, accents facultatifs | `ete nice`, `"à nice"`, `*.png` |
| Nature et extension | `type:images`, `ext:jpg,png` |
| Taille | `taille:>10mo`, `taille:<1ko` |
| Date de modification | `date:<7j`, `date:>1sem` |
| Texte dans le fichier | `contenu:budget` |

**Copier sans crainte.** Pause, reprise et arrêt sans fichier à moitié écrit. Un nom déjà pris est
toujours signalé : garder les deux, remplacer ou ignorer. L'ancien va à la corbeille ; sur une clé USB, qui
n'en a pas, Ariane prévient qu'il sera effacé. En option, chaque
copie est relue et comparée.

**Pour les petits PC.** Le mode performance (dans les paramètres, `Ctrl+,`, ou `Ctrl+K` puis « performance ») coupe les
animations, la transparence, les étoiles et les planètes, et ne mesure plus les dossiers tout seul. « Analyser
l'espace » garde l'arborescence et la carte.

![Deux volets : la liste à gauche, la vue Espace à droite](assets/captures/volets.png)

**Et aussi**

- onglets et deux volets, rouverts comme on les a laissés ;
- quatre vues : liste, grille avec miniatures, colonnes, espace ;
- le plus récent en haut, dossiers et fichiers mêlés, ou un autre tri d'un clic sur une colonne ;
- Documents, Images, Téléchargements et les autres dossiers personnels rangés par type, puis par nom : dossiers, images, vidéos,
  documents… ;
- dans la liste, un clic déplie un dossier sur place, un double-clic y entre ;
- avec WinRAR installé, entrer dans une archive d'un double-clic, l'extraire ou compresser en ZIP au clic droit ;
- sélection de plusieurs fichiers en gardant le clic gauche appuyé ;
- aperçu des images, du texte coloré et des dossiers, en grand avec la barre d'espace ;
- étagère (`Ctrl+E`) où poser des fichiers le temps de changer de dossier ;
- renommage de plusieurs fichiers avec le résultat affiché avant d'agir ;
- recherche des doublons, en gardant toujours une copie intacte ;
- « Qui utilise ce fichier ? », pour savoir quel programme le bloque ;
- état Git des fichiers ;
- fichiers en ligne (OneDrive et autres) jamais téléchargés par un aperçu ou une mesure.

![La vue en grille, avec les miniatures](assets/captures/grille.png)

![La vue en liste, en couleurs claires](assets/captures/liste-clair.png)

## Raccourcis

| Touche | Action | Touche | Action |
| --- | --- | --- | --- |
| `Ctrl+K` | Aller à, ou faire… | `Ctrl+Z` / `Ctrl+Y` | Annuler / rétablir |
| `Ctrl+L` | Taper un chemin | `Ctrl+J` | Voir le fil des actions |
| `Ctrl+F` | Filtrer le dossier | `F2` | Renommer (un ou plusieurs) |
| `Alt+←` / `Alt+→` | Retour / suivant | `Suppr` | Mettre à la corbeille |
| `Alt+↑` / `Alt+↓` | Remonter / redescendre le fil | `Ctrl+Maj+N` | Nouveau dossier |
| `Ctrl+1` à `Ctrl+4` | Liste, grille, colonnes, espace | `Ctrl+E` | Poser sur l'étagère |
| `Ctrl+T` / `Ctrl+W` | Nouvel onglet / le fermer | `Ctrl+D` | Chercher les doublons |
| `F3`, puis `Tab` | Deux volets, passer de l'un à l'autre | `Ctrl+M` | Faire le ménage |
| `F7` / `F8` | Copier / déplacer vers l'autre volet | `Espace` | Aperçu en grand |

Toutes les commandes, avec leur touche, sont dans `Ctrl+K`.

## L'apparence

Un voile léger sur le flou de Windows 11, des angles doux, de l'air entre les lignes et presque aucun
trait. Des icônes pleines et vives, une couleur par nature de fichier, et le rouge du fil réservé à
l'endroit où l'on est. La vue Espace est un ciel de nuit, même en couleurs claires ; « Fond étoilé »,
dans les paramètres, lui rend le fond du reste d'Ariane. Les fenêtres de choix restent opaques, pour
bien se lire. Si les effets de transparence de Windows sont coupés, le fond devient uni.

Les captures montrent un dossier d'essai et un disque de Windows, posés sur un fond dégradé.

## Construire

Il faut Rust (récent, chaîne MSVC) et le SDK Windows.

```powershell
cargo build --release
```

L'exécutable est `target\release\ariane.exe`, sans rien d'autre à installer. L'installateur se compile
avec Inno Setup 6, après avoir copié l'exécutable en `dist\Ariane.exe` :

```powershell
ISCC installer\ariane.iss
```

Tests :

```powershell
cargo test
```

Réglages et fil sont dans `%LOCALAPPDATA%\Ariane`. Rien n'est envoyé sur Internet.

### Organisation

- `core/` : tout ce qui touche au disque, sans interface et testé. Chaque changement passe par `ops::run`,
  qui renvoie les étapes inverses gardées dans le fil.
- `src/` : l'interface, avec [GPUI Kit](https://crates.io/crates/gpui-kit). Les commandes sont dans une seule
  table, `COMMANDS`, qui alimente les touches, les menus et la palette.

## Limites connues

- Pas de lecture directe de la table NTFS, qui demande les droits administrateur : analyser un disque
  entier prend plus longtemps qu'avec WizTree.
- Un fichier présent sous plusieurs noms (liens physiques, nombreux dans `C:\Windows`) est compté à chaque nom.
- Le ménage ne touche ni aux dossiers de Windows, ni à ce qui demande les droits administrateur.
- Pas encore : serveurs SFTP, étiquettes.
- `Win+E` peut ouvrir Ariane, mais un dossier ouvert depuis une autre application s'ouvre toujours dans
  l'Explorateur.

## D'où viennent les idées

Aucun code n'a été repris. Les idées viennent de l'étude de ces projets :

- l'esprit et l'ambition : [argus](https://github.com/ray-lea/argus), [Arke](https://github.com/Koimsurai/Arke) ;
- l'espace et le ménage : WinDirStat, SquirrelDisk, WizTree, dua, ncdu, czkawka, fclones ;
- la navigation : zoxide, fzf, broot, yazi, ranger, Marta, fman ;
- le reste : Files, Spacedrive, Double Commander, OneCommander, File Pilot, QuickLook, Everything,
  PowerRename, Dropover, TeraCopy.

## Licence

[MIT](LICENSE)
