<p align="center"><img src="../assets/logo.png" width="104" alt="Logo de LazyLoop"></p>

<h1 align="center">LazyLoop</h1>

<p align="center"><b>Un petit enregistreur de macros pour Windows 11 qui voit ce qu’il y a à l’écran.</b><br>
Enregistrez souris et clavier, cliquez sur des images, lisez des nombres et faites tourner plusieurs séquences en même temps.</p>

<p align="center">
<a href="../README.md">English</a> ·
<a href="README.de.md">Deutsch</a> ·
<b>Français</b> ·
<a href="README.es.md">Español</a> ·
<a href="README.ru.md">Русский</a> ·
<a href="README.zh-CN.md">简体中文</a>
</p>

![LazyLoop avec une macro enregistrée, ses étapes et une étape image à droite](images/fr/main.jpg)

Détendez-vous, LazyLoop se charge de répéter. C’est un seul fichier exe d’environ 2,8 Mo, écrit en Rust. Pas d’installation, pas de compte, pas de télémétrie.

## Ce qu’il sait faire

| | |
| --- | --- |
| **Enregistrer et modifier** | Clics, touches, texte saisi, défilement, glissements et mouvements de caméra deviennent des étapes que vous pouvez modifier, déplacer, copier et désactiver. |
| **Cliquer sur des images** | Tracez un cadre autour d’un bouton et LazyLoop clique dessus où qu’il apparaisse, sur toutes les occurrences à la fois ou même dans une autre taille. |
| **Cliquer sur du texte** | Saisissez ce qui est écrit sur le bouton et LazyLoop clique dessus, sans capture d’écran. Cela marche aussi quand le bouton change de taille ou de couleur. |
| **Voir ce qu’il voit** | La vue en direct encadre tout ce que LazyLoop reconnaît et indique son degré de certitude. Vous voyez aussitôt pourquoi quelque chose n’est pas cliqué. |
| **Attendre une couleur, lire un nombre** | Continuer quand un point change de couleur ou quand un compteur atteint `500`, `10K` ou `2,5M`. |
| **Décider avec Si-alors** | Une seule étape surveille plusieurs images, textes, couleurs et nombres et lance la séquence qui convient. |
| **Boucles et compteurs** | Répétez seulement quelques étapes, quittez la boucle dès qu’une image apparaît, ou faites quelque chose en plus toutes les dix fois. |
| **Faire deux choses à la fois** | Une séquence parallèle appuie sur une touche toutes les quelques secondes pendant que la séquence principale attend une image. Les clics ne se gênent jamais. |
| **Rester dans une fenêtre** | Liez une macro à un programme. Positions et images s’adaptent si la fenêtre change de taille, et les autres fenêtres restent intactes. |
| **Se débloquer** | Si le même endroit est cliqué encore et encore sans effet, la macro recommence ou lance une séquence de votre choix. |
| **Tourner toute seule** | Répétez selon un nombre, une durée, jusqu’à une heure ou sans fin. Lancez selon un planning et enchaînez avec la macro suivante. |
| **Prévenir votre téléphone** | Discord ou ntfy vous avertit quand une macro se termine, se bloque ou perd sa fenêtre, avec une image de la fenêtre si vous le souhaitez. |
| **Vous laisser la place** | Dès que vous touchez la souris ou le clavier, la macro se met en pause. Elle reprend après quelques secondes de calme. |
| **Garder ses configs** | Enregistrez les macros terminées avec leurs images dans l’onglet Configs, rechargez-les en un clic et partagez-les sous forme de fichier. |
| **Rester à jour** | Les nouvelles versions sont téléchargées depuis GitHub, vérifiées avec leur SHA-256 et utilisées au prochain démarrage. Vous pouvez le désactiver. |

## Vu de plus près

| Si-alors avec nombres et images | Statistiques pour chaque macro |
| :---: | :---: |
| ![Étape Si-alors avec un nombre et une image](images/fr/if-then.jpg) | ![Statistiques avec durée, détections et les 14 derniers jours](images/fr/stats.jpg) |
| **Aide en cas de blocage, taille de la fenêtre, planification** | **Huit thèmes, clairs et sombres** |
| ![Options d’une macro](images/fr/options.jpg) | ![Réglages avec thèmes, couleur d’accent et opacité](images/fr/themes.jpg) |
| **Boucles et compteurs** | **Vue en direct : vert pour trouvé, orange pour trop différent** |
| ![Boucles imbriquées, une étape texte et un compteur](images/fr/loops.jpg) | ![Cadres autour des boutons et textes reconnus, avec pourcentages](images/fr/live.jpg) |

Pendant la lecture, une petite pastille montre ce qui se passe et s’écarte toute seule :

<p align="center"><img src="images/fr/pill.jpg" width="460" alt="Pastille avec bouton d’arrêt, étape en cours et temps restant"></p>

## Premiers pas

1. Téléchargez [LazyLoop.exe](https://github.com/diffsource/lazyloop/releases/latest) et lancez-le, ou [compilez-le vous-même](#compiler).
2. Appuyez sur **F9**, faites ce qui doit être répété, puis appuyez de nouveau sur **F9**.
3. **F10** lance la lecture, **F10** l’arrête.

| Touche | Effet |
| --- | --- |
| **F9** | Démarrer et arrêter l’enregistrement |
| **F10** | Lancer et arrêter la lecture |
| Souris dans le coin supérieur gauche | Arrête tout immédiatement |
| Touche dédiée par macro | Lance et arrête cette macro depuis n’importe où |

Les touches se changent dans les réglages, tout comme la langue : anglais, allemand, français, espagnol, russe et chinois simplifié.

**Cliquer sur un bouton dès qu’il apparaît :** choisissez *Ajouter une étape*, puis *Chercher une image*, et tracez un cadre autour du bouton.

**Appuyer sur une touche en même temps :** choisissez *+ Nouvelle* à côté de *Principale*, puis *En parallèle, tourne en continu*, et ajoutez la touche.

**Répéter seulement quelques étapes :** sélectionnez-les, clic droit, puis *Mettre en boucle*.

**Comprendre pourquoi rien n’est cliqué :** cliquez sur l’œil dans la pastille pendant la lecture.

**Recevoir un message :** collez dans les réglages un webhook Discord ou l’adresse d’un sujet [ntfy.sh](https://ntfy.sh). L’adresse reste sur votre PC.

## Bon à savoir

- LazyLoop est fait pour **Windows 11**. Les autres versions ne sont pas testées.
- L’exe n’est pas signé. Si Windows affiche un avertissement, choisissez *Informations complémentaires*, puis *Exécuter quand même*. Smart App Control bloque entièrement les programmes non signés.
- Nombres et textes sont lus par la reconnaissance de texte de Windows. Si elle manque, LazyLoop vous dit quoi ajouter. Une écriture très fantaisiste se trouve mieux sous forme d’image.
- Un programme lancé en tant qu’administrateur ne peut être contrôlé que si LazyLoop l’est aussi.
- Si un jeu renvoie une image noire, passez-le en fenêtre sans bordure au lieu du plein écran.
- Certains programmes et jeux interdisent les macros. Vérifiez d’abord leurs règles.

## Vos données

Macros, images, réglages, statistiques et journal se trouvent dans `%APPDATA%\LazyLoop`. S’il existe un dossier `daten` à côté de l’exe, LazyLoop l’utilise et devient ainsi portable. LazyLoop ne se connecte à Internet que pour demander à GitHub s’il existe une nouvelle version, ce que vous pouvez désactiver dans les réglages, et pour envoyer les messages que vous configurez vous-même.

*Exporter* enregistre une macro avec ses images dans un fichier `.lazyloop`, ou toutes vos macros à la fois. Un planning arrive désactivé, pour que rien ne démarre par surprise. Ceci lance une macro directement :

```powershell
LazyLoop.exe --import "Ma macro.lazyloop" --start "Ma macro"
```

`--tray` démarre LazyLoop sans fenêtre.

## Compiler

Il vous faut [Rust](https://rustup.rs). Ensuite :

```powershell
cargo build --release
```

Il est compilé et testé avec la chaîne d’outils `stable-x86_64-pc-windows-gnu`, qui se passe de Visual Studio.

L’exe se trouve dans `target\release`. Rust écrit dans le fichier des chemins de votre PC, y compris le nom de votre compte. Pour partager l’exe, compilez-le ainsi :

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo\registry\src=crates"
cargo build --release
```

`cargo test` lance les tests. Ils n’envoient jamais de vraies saisies.

## Participer

Une erreur ou un manque ? [Ouvrez un ticket](https://github.com/diffsource/lazyloop/issues).

**Les traductions** se trouvent dans [`lang`](../lang). Les textes allemands du code servent de clés, chaque fichier leur associe une langue. Un test signale les textes manquants. Cette commande dessine toutes les vues dans une langue et nomme les textes trop longs :

```powershell
$env:LAZYLOOP_LANG = "fr"; $env:LAZYLOOP_SHOTS = "$PWD\target\shots"
cargo test -- --ignored --nocapture app::tests::bilder
```

Si LazyLoop vous est utile, une étoile aide les autres à le trouver.

## Licence

[MIT](../LICENSE). Les licences des bibliothèques utilisées se trouvent dans [THIRD-PARTY.txt](../THIRD-PARTY.txt).
