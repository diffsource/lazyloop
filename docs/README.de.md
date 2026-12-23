<p align="center"><img src="../assets/logo.png" width="104" alt="Logo von LazyLoop"></p>

<h1 align="center">LazyLoop</h1>

<p align="center"><b>Ein kleiner Makro-Rekorder für Windows 11, der sieht, was auf dem Bildschirm ist.</b><br>
Maus und Tastatur aufnehmen, auf Bilder und Texte klicken, Zahlen lesen und mehrere Abläufe gleichzeitig laufen lassen.</p>

<p align="center">
<a href="../README.md">English</a> ·
<b>Deutsch</b> ·
<a href="README.fr.md">Français</a> ·
<a href="README.es.md">Español</a> ·
<a href="README.ru.md">Русский</a> ·
<a href="README.zh-CN.md">简体中文</a>
</p>

![LazyLoop mit einem aufgenommenen Makro, seinen Schritten und einem Bild-Schritt rechts](images/de/main.jpg)

Du lehnst dich zurück, LazyLoop wiederholt. Es ist eine einzelne exe mit rund 2,8 MB, geschrieben in Rust. Keine Installation, kein Konto, keine Telemetrie.

## Was es kann

| | |
| --- | --- |
| **Aufnehmen und ändern** | Klicks, Tasten, getippter Text, Scrollen, Ziehen und Kameradrehungen werden zu Schritten, die du ändern, verschieben, kopieren und ausschalten kannst. |
| **Auf Bilder klicken** | Zieh einen Rahmen um einen Knopf, und LazyLoop klickt ihn an, wo er auch auftaucht. Auf Wunsch alle Treffer auf einmal oder auch in anderer Größe. |
| **Auf Texte klicken** | Schreib hin, was auf dem Knopf steht, und LazyLoop klickt ihn an, ganz ohne Screenshot. Das klappt auch, wenn der Knopf mal größer oder anders gefärbt ist. |
| **Sehen, was es sieht** | Die Live-Ansicht zeichnet Rahmen um alles, was LazyLoop erkennt, und zeigt, wie sicher es ist. So siehst du sofort, warum etwas nicht angeklickt wird. |
| **Auf Farben warten, Zahlen lesen** | Weitermachen, wenn ein Punkt die Farbe wechselt oder ein Zähler `500`, `10K` oder `2,5M` erreicht. |
| **Mit Wenn-dann entscheiden** | Ein Schritt achtet auf mehrere Bilder, Texte, Farben und Zahlen zugleich und startet den passenden Ablauf. |
| **Schleifen und Zähler** | Wiederhol nur ein paar Schritte, verlass die Schleife, sobald ein Bild auftaucht, oder mach bei jedem zehnten Mal etwas extra. |
| **Zwei Dinge gleichzeitig** | Ein Nebenablauf drückt alle paar Sekunden eine Taste, während der Hauptablauf auf ein Bild wartet. Die Klicks kommen sich nie in die Quere. |
| **In einem Fenster bleiben** | Binde ein Makro an ein Programm. Positionen und Bilder wachsen mit, wenn das Fenster eine andere Größe hat, und andere Fenster bleiben unberührt. |
| **Sich selbst befreien** | Wird immer wieder dasselbe angeklickt, ohne dass sich etwas tut, beginnt das Makro von vorn oder startet einen Ablauf deiner Wahl. |
| **Von allein laufen** | Wiederholen nach Anzahl, Dauer, bis zu einer Uhrzeit oder endlos. Nach Zeitplan starten und mit dem nächsten Makro weitermachen. |
| **Nachricht aufs Handy** | Discord oder ntfy meldet, wenn ein Makro endet, festhängt oder sein Fenster verliert, auf Wunsch mit einem Bild vom Fenster. |
| **Platz machen** | Sobald du Maus oder Tastatur benutzt, macht das Makro Pause. Nach ein paar ruhigen Sekunden geht es weiter. |
| **Configs sammeln** | Speichere fertige Makros samt Bildern im Tab Configs, lade sie mit einem Klick wieder und gib sie als Datei weiter. |
| **Aktuell bleiben** | Neue Versionen kommen von GitHub, werden mit ihrer SHA-256-Prüfsumme verglichen und gelten ab dem nächsten Start. Das lässt sich ausschalten. |

## Ein genauerer Blick

| Wenn-dann mit Zahlen und Bildern | Statistik für jedes Makro |
| :---: | :---: |
| ![Wenn-dann-Schritt mit einer Zahl und einem Bild](images/de/if-then.jpg) | ![Statistik mit Laufzeit, Treffern und den letzten 14 Tagen](images/de/stats.jpg) |
| **Hilfe beim Festhängen, Fenstergröße, Zeitplan** | **Acht Farbwelten, hell und dunkel** |
| ![Optionen eines Makros](images/de/options.jpg) | ![Einstellungen mit Farbwelten, Akzentfarbe und Deckkraft](images/de/themes.jpg) |
| **Schleifen und Zähler** | **Live-Ansicht: Grün ist gefunden, Orange zu unähnlich** |
| ![Verschachtelte Schleifen, ein Text-Schritt und ein Zähler](images/de/loops.jpg) | ![Rahmen um erkannte Knöpfe und Texte mit Prozentzahl](images/de/live.jpg) |

Solange ein Makro läuft, zeigt eine kleine Pille, was gerade passiert, und weicht von allein aus:

<p align="center"><img src="images/de/pill.jpg" width="460" alt="Pille mit Stopp-Knopf, aktuellem Schritt und Restzeit"></p>

## Loslegen

1. [LazyLoop.exe](https://github.com/diffsource/lazyloop/releases/latest) herunterladen und starten, oder [selbst bauen](#bauen).
2. **F9** drücken, vormachen, was sich wiederholen soll, und wieder **F9** drücken.
3. **F10** spielt ab, noch einmal **F10** stoppt.

| Taste | Was sie tut |
| --- | --- |
| **F9** | Aufnahme starten und beenden |
| **F10** | Abspielen und stoppen |
| Maus in die linke obere Ecke | Stoppt sofort alles |
| Eigene Taste je Makro | Startet und stoppt dieses Makro von überall |

Die Tasten lassen sich in den Einstellungen ändern, genauso die Sprache: Englisch, Deutsch, Französisch, Spanisch, Russisch und vereinfachtes Chinesisch.

**Einen Knopf anklicken, sobald er auftaucht:** *Schritt hinzufügen*, dann *Bild suchen*, und einen Rahmen um den Knopf ziehen.

**Nebenbei eine Taste drücken:** neben *Hauptablauf* auf *+ Ablauf*, dann *Nebenbei, läuft ständig mit*, und die Taste hinzufügen.

**Nur einige Schritte wiederholen:** markieren, Rechtsklick, *In Schleife packen*.

**Herausfinden, warum etwas nicht angeklickt wird:** beim Abspielen auf das Auge in der Pille klicken.

**Eine Nachricht bekommen:** in den Einstellungen einen Discord-Webhook oder ein Thema von [ntfy.sh](https://ntfy.sh) einfügen. Die Adresse bleibt auf deinem PC.

## Gut zu wissen

- LazyLoop ist für **Windows 11** gemacht. Andere Versionen sind nicht getestet.
- Die exe ist nicht signiert. Warnt Windows davor, wähl *Weitere Informationen* und dann *Trotzdem ausführen*. Smart App Control blockiert unsignierte Programme ganz.
- Zahlen und Texte liest die Texterkennung von Windows. Fehlt sie, sagt LazyLoop, was du hinzufügen musst. Sehr verspielte Schrift findet es als Bild besser.
- Ein Programm mit Adminrechten lässt sich nur steuern, wenn auch LazyLoop als Administrator läuft.
- Liefert ein Spiel ein schwarzes Bild, stell es auf randloses Fenster statt Vollbild.
- Manche Programme und Spiele erlauben keine Makros. Schau vorher in ihre Regeln.

## Deine Daten

Makros, Bilder, Einstellungen, Statistik und Protokoll liegen in `%APPDATA%\LazyLoop`. Gibt es neben der exe einen Ordner `daten`, benutzt LazyLoop diesen und ist damit portabel. Ins Internet geht LazyLoop nur, um bei GitHub nach einer neuen Version zu fragen, was du in den Einstellungen ausschalten kannst, und für die Nachrichten, die du selbst einrichtest.

*Exportieren* speichert ein Makro samt Bildern als `.lazyloop`-Datei oder gleich alle deine Makros. Ein Zeitplan kommt ausgeschaltet an, damit nichts überraschend startet. So startet ein Makro direkt:

```powershell
LazyLoop.exe --import "Mein Makro.lazyloop" --start "Mein Makro"
```

`--tray` startet LazyLoop ohne Fenster.

## Bauen

Du brauchst [Rust](https://rustup.rs). Dann:

```powershell
cargo build --release
```

Gebaut und getestet ist es mit der Toolchain `stable-x86_64-pc-windows-gnu`, die ohne Visual Studio auskommt.

Die exe liegt danach in `target\release`. Rust schreibt Pfade deines PCs in die Datei, samt Kontonamen. Willst du die exe weitergeben, bau sie so:

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo\registry\src=crates"
cargo build --release
```

`cargo test` startet die Tests. Sie senden keine echten Eingaben.

## Mitmachen

Einen Fehler gefunden, oder es fehlt etwas? [Schreib ein Issue](https://github.com/diffsource/lazyloop/issues).

**Übersetzungen** liegen in [`lang`](../lang). Die deutschen Texte im Quelltext sind die Schlüssel, jede Datei ordnet ihnen eine Sprache zu. Ein Test nennt fehlende Texte. Dieser Befehl zeichnet alle Ansichten in einer Sprache und nennt Texte, die nicht passen:

```powershell
$env:LAZYLOOP_LANG = "fr"; $env:LAZYLOOP_SHOTS = "$PWD\target\shots"
cargo test -- --ignored --nocapture app::tests::bilder
```

Wenn dir LazyLoop hilft, lass einen Stern da. So finden es auch andere.

## Lizenz

[MIT](../LICENSE). Die Lizenzen der verwendeten Bibliotheken stehen in [THIRD-PARTY.txt](../THIRD-PARTY.txt).
