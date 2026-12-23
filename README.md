<p align="center"><img src="assets/logo.png" width="104" alt="LazyLoop logo"></p>

<h1 align="center">LazyLoop</h1>

<p align="center"><b>A small macro recorder for Windows 11 that sees what is on the screen.</b><br>
Record mouse and keyboard, click on images and text, read numbers and let several flows run at the same time.</p>

<p align="center">
<b>English</b> ·
<a href="docs/README.de.md">Deutsch</a> ·
<a href="docs/README.fr.md">Français</a> ·
<a href="docs/README.es.md">Español</a> ·
<a href="docs/README.ru.md">Русский</a> ·
<a href="docs/README.zh-CN.md">简体中文</a>
</p>

![LazyLoop with a recorded macro, its steps and an image step on the right](docs/images/en/main.jpg)

You lean back, LazyLoop does the repeating. It is a single exe of about 2.8 MB, written in Rust. No installer, no account, no telemetry.

## What it can do

| | |
| --- | --- |
| **Record and edit** | Clicks, keys, typed text, scrolling, dragging and camera turns become steps that you can change, move, copy and switch off. |
| **Click on images** | Drag a frame around a button and LazyLoop clicks it wherever it shows up, also every match at once or in another size. |
| **Click on text** | Type what the button says and LazyLoop clicks it, without a screenshot. It still works when the button changes its size or color. |
| **See what it sees** | Live view draws frames around everything LazyLoop finds and shows how sure it is. You see at once why something is not clicked. |
| **Wait for colors, read numbers** | Continue when a pixel changes its color, or when a counter reaches `500`, `10K` or `2.5M`. |
| **Decide with If-then** | One step watches several images, texts, colors and numbers at once and starts the flow that fits. |
| **Loop and count** | Repeat just a few steps, leave the loop when an image shows up, or do something extra every tenth time. |
| **Do two things at once** | A parallel flow keeps pressing a key every few seconds while the main flow waits for an image. Clicks never get mixed up. |
| **Stay in one window** | Tie a macro to a program. Positions and images scale when the window has a different size, and other windows are left alone. |
| **Get unstuck** | If the same thing is clicked again and again and nothing happens, the macro starts over or runs a flow you chose. |
| **Run on its own** | Repeat by count, duration, until a time or endlessly. Start on a schedule and continue with the next macro. |
| **Message your phone** | Discord or ntfy tells you when a macro ends, gets stuck or loses its window, with a picture of the window if you like. |
| **Make room for you** | Touch the mouse or keyboard and the macro pauses. It continues after a few seconds of quiet. |
| **Keep your configs** | Save finished macros with their images in the Configs tab, load them again with one click and share them as a file. |
| **Stay up to date** | New versions are downloaded from GitHub, checked against their SHA-256 and used from the next start. You can switch that off. |

## A closer look

| If-then with numbers and images | Statistics for every macro |
| :---: | :---: |
| ![If-then step with a number case and an image case](docs/images/en/if-then.jpg) | ![Statistics with running time, matches and a chart of the last 14 days](docs/images/en/stats.jpg) |
| **Help when stuck, window size, schedule** | **Eight themes, light and dark** |
| ![Options of a macro](docs/images/en/options.jpg) | ![Settings with themes, accent colors and opacity](docs/images/en/themes.jpg) |
| **Loops and counters** | **Live view: green is found, orange is not similar enough** |
| ![Nested loops, a text step and a counter](docs/images/en/loops.jpg) | ![Frames around found buttons and text, with percentages](docs/images/en/live.jpg) |

While a macro runs, a small pill shows what is happening and moves out of the way by itself:

<p align="center"><img src="docs/images/en/pill.jpg" width="460" alt="Pill with a stop button, the current step and the time left"></p>

## Get started

1. Download [LazyLoop.exe](https://github.com/diffsource/lazyloop/releases/latest) and start it, or [build it yourself](#build).
2. Press **F9**, do what should be repeated, press **F9** again.
3. Press **F10** to play it and **F10** to stop.

| Key | What it does |
| --- | --- |
| **F9** | Start and stop recording |
| **F10** | Play and stop |
| Mouse into the top left corner | Stops everything at once |
| Your own key per macro | Starts and stops that macro from anywhere |

You can change the keys in the settings. The settings also switch the language: English, German, French, Spanish, Russian and Simplified Chinese.

**Click a button whenever it appears:** choose *Add step*, then *Find image*, and drag a frame around the button.

**Press a key in the meantime:** choose *+ Flow* next to *Main flow*, then *Parallel, runs all the time*, and add the key.

**Repeat only some steps:** select them, right-click and choose *Wrap in a loop*.

**Find out why something is not clicked:** click the eye on the pill while the macro runs.

**Get a message:** paste a Discord webhook or a topic address from [ntfy.sh](https://ntfy.sh) in the settings. The address stays on your PC.

## Good to know

- LazyLoop is made for **Windows 11**. Other versions are not tested.
- The exe is not signed. If Windows warns you, choose *More info*, then *Run anyway*. Smart App Control blocks unsigned programs completely.
- Numbers and text are read by the text recognition built into Windows. If it is missing, LazyLoop tells you what to add. Very fancy lettering is easier to find as an image.
- A program that runs as administrator can only be controlled when LazyLoop runs as administrator too.
- If a game returns a black picture, set it to borderless window instead of full screen.
- Some programs and games do not allow macros. Check their rules first.

## Your data

Macros, images, settings, statistics and the log are stored in `%APPDATA%\LazyLoop`. If there is a folder called `daten` next to the exe, LazyLoop uses that one, which makes it portable. LazyLoop only goes online to ask GitHub for a new version, which you can switch off in the settings, and to send the messages you set up yourself.

*Export* saves a macro together with its images as a `.lazyloop` file, or all of your macros at once. A schedule arrives switched off, so nothing starts by surprise. This starts a macro directly:

```powershell
LazyLoop.exe --import "My macro.lazyloop" --start "My macro"
```

`--tray` starts LazyLoop without a window.

## Build

You need [Rust](https://rustup.rs). Then:

```powershell
cargo build --release
```

It is built and tested with the toolchain `stable-x86_64-pc-windows-gnu`, which needs no Visual Studio.

The exe is in `target\release`. Rust writes paths of your PC into the file, including your account name. To pass the exe on, build it like this:

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo\registry\src=crates"
cargo build --release
```

`cargo test` runs the tests. They never send real input.

## Help out

Found a mistake or missing something? [Open an issue](https://github.com/diffsource/lazyloop/issues).

**Translations** live in [`lang`](lang). The German texts in the source are the keys, every file maps them to one language. A test lists missing texts, and this draws every view in one language and names texts that do not fit:

```powershell
$env:LAZYLOOP_LANG = "fr"; $env:LAZYLOOP_SHOTS = "$PWD\target\shots"
cargo test -- --ignored --nocapture app::tests::bilder
```

If LazyLoop is useful to you, a star helps others find it.

## License

[MIT](LICENSE). The licenses of the libraries used are in [THIRD-PARTY.txt](THIRD-PARTY.txt).
