# PokeSight (Rust)

A Rust port of PokeSight: it reads the opponents' names from your emulator's battle screen with Tesseract
OCR and shows their weaknesses, your team's best moves, the best switch-ins, team coverage, learnable moves
and which Pokémon are worth catching.

It uses the same game data as the Java version (`../src/main/resources`, embedded at build time) and the
same settings files (`%APPDATA%\PokeSight` on Windows, `~/.pokesight` elsewhere). A team or capture area
saved by one version is read by the other.

What it adds over the Java version:

- **Spanish**: official games can be played in Spanish (Pokémon, moves and types in Spanish, read with
  the Spanish OCR model), and the interface can be in Spanish too (Settings). The Spanish
  names come from PokeAPI through `tools/generate-spanish-names.py` into `data/names-es.yaml`.
- With no area selected, the whole screen is read in tiles, and PokeSight's own window is never read.
- It updates itself on Windows: it downloads the new exe from the `windows-build` branch, checks its size and
  SHA-256 against `latest.json`, and swaps it in; the next start runs the new version (see below).
- A Settings window: interface language, which parts of the opponent cards are shown, and updates.

## Why Rust

- One small native executable. There is no JVM or jlink runtime, and the app starts instantly.
- It is a companion that captures and reads the screen every 700 ms. Native image preprocessing and low
  memory keep it light next to an emulator.
- The type chart, learnsets and rulesets are checked by the compiler, and the logic is covered by unit tests.

## Building

You need Rust 1.95 or newer (eframe needs it), plus Tesseract and Leptonica (the C libraries) and clang, which `bindgen` uses.

**Linux (Debian/Ubuntu)**

```bash
sudo apt install libtesseract-dev libleptonica-dev clang libegl-dev libxcb1-dev libpipewire-0.3-dev libspa-0.2-dev libgbm-dev libdbus-1-dev libwayland-dev libxcb-shm0-dev libxcb-randr0-dev
```

```bash
cargo build --release
```

**Windows .exe from Linux**: `tools/build-windows.sh` cross-compiles one self-contained `PokeSight.exe`
(Tesseract, Leptonica and the OCR models inside; only Windows' own DLLs needed) and packs it into
`dist/PokeSight-win.zip`. It builds Tesseract and Leptonica as static MinGW libraries the first time.

```bash
tools/build-windows.sh
```

**On Windows itself** (not yet tested): install the libraries with [vcpkg](https://vcpkg.io), then build
with `VCPKG_ROOT`, `VCPKGRS_TRIPLET=x64-windows-static-md` and `LIBCLANG_PATH` (LLVM's `bin`) set.

```bash
vcpkg install tesseract:x64-windows-static-md
```

```bash
cargo build --release
```

The build downloads the English and German OCR models (tessdata_fast 4.1.0, checked by SHA-256) and embeds
them in the executable. To build offline, point `POKESIGHT_TESSDATA` at a folder that holds
`eng.traineddata` and `deu.traineddata`.

To build without OCR (names are then picked by hand with "Add Pokémon…"):

```bash
cargo build --release --no-default-features
```

## Automatic builds and releases

`.github/workflows/rust.yml` runs the tests and builds `PokeSight-win.zip` on every push that changes the Rust
version; the zip is a downloadable artifact of the run.

To release a new version:

1. Raise `version` in `Cargo.toml` (the apps only take a higher version).
2. Write what's new in `release-notes.md`; the apps show it when they offer the update.
3. Push to `main`.

The run on `main` sees a version without a `rust-vX.Y.Z` tag, creates the tag and a GitHub release with the zip,
and replaces the `windows-build` branch with `PokeSight.exe`, `PokeSight-win.zip` and `latest.json`, which the
installed apps update from. Pushing an annotated tag `rust-vX.Y.Z` releases too (title and notes from its message).

Without Actions, `tools/build-windows.sh` writes the same three files to `dist/` (`POKESIGHT_NOTES` sets the notes);
put them on the `windows-build` branch by hand.

## Trying the reader without the UI

```bash
cargo run --example scan -- platinum ES screenshot.png
```

Add `moves` at the end to read a fight menu instead of opponent names.

## Layout

| Module | What it does |
| --- | --- |
| `ruleset`, `game`, `resources` | Types, species, moves, learnsets and the per-game rules |
| `matchup`, `catching` | Weaknesses, best moves, switch-ins, team coverage, catch advice |
| `ocr` | Image preprocessing, HP bar detection, learned glyphs, Tesseract |
| `battle` | Name matching, the battle scanner, the move reader and the background monitor |
| `capture` | Screen capture (`xcap`) |
| `settings`, `sprite`, `update` | Settings files, sprite cache and downloads, update check |
| `ui` | The egui interface |

## Tests

```bash
cargo test
```
