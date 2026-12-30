# Speed Read

iPhone app that flashes the EPUBs of a [BookOrbit](https://github.com/bookorbit/bookorbit) library one word at a time, with the focal letter in red. It starts where BookOrbit says you stopped and sends position and reading time back. The focus mode leaves only the word on the screen. Downloaded books work offline and are synced later.

It stops for pictures and tables and shows them whole. Long words come in syllables, and numbers keep their units.

Each BookOrbit library has its own shelf; the app shows those that hold an EPUB.

The interface is in German. An early personal project, not connected to BookOrbit.

Not in it: audiobooks, comics, PDFs, notes, statistics.

## Run it

You need a Mac with Xcode, [Bun](https://bun.sh), Rust, a BookOrbit server (tested with 3.14) and an API key from its settings with read and write access.

```sh
git clone https://github.com/expo/exact.git
git -C exact checkout dc2859de146ae233e87cd9926a011ca85e034a68   # the version this app is built with
git clone https://github.com/itslucadev/speed-read.git
cd speed-read
bun exact.mjs ios --run                                          # in the simulator
bun exact.mjs ios --device --release --phone <udid> --run        # on an iPhone
```

For your own iPhone, set your own `id` in `app.json` first. Exact is still before 1.0, so other versions of it may not build this app.

## How it works

- `app.contract`: the screens ([Exact](https://github.com/expo/exact) Contract).
- `app.forma`: the colours, light and dark. `assets/fonts`: Cinzel, Jost and EB Garamond (SIL Open Font License, texts beside them).
- `data/src`: the data, in Rust. `dom.rs` and `position.rs` read chapters and make the same EPUB CFIs as foliate-js in BookOrbit's reader; `figure.rs` finds pictures and tables; `token.rs` decides what is flashed at once (syllables of long words, "10 %", "z. B.", brackets around every word between them); `chapter.rs` gives each its time; `app.rs` holds library, sync and offline copies.
- The address and API key are in the Keychain. The app talks to BookOrbit directly: `https`, or `http://localhost:3917` for the test server.
- `reference/`: the earlier JavaScript position code, kept to compare against.
- `art/icon.swift` draws the icons in `assets/`.

## Commands

```sh
bun exact.mjs test ios      # app.test.contract, with faked server replies
bun exact.mjs verify ios    # the same, plus light, dark and largest text
cd data && cargo test       # words, positions, dates
bun exact.mjs lock          # after changing dependencies
```

## Known differences and gaps

- Words stop for pictures and for tables of short entries; captions are shown with them instead of flashed. Left out: small ornaments, initials, drawings written into the page as `svg`, pictures from outside the book. The rules are in `figure.rs`.
- A picture that could not be fetched still stops the words and says so.
- The percentage comes from chapter sizes and the word's place in its chapter. BookOrbit's web reader works it out differently, so the two can be a few points apart. The position itself is exact to the word.
- BookOrbit keeps "read" when a finished book is started again. The app lists it under "Weiterlesen" when that status was automatic and progress is under 90 %.

## License

[GPL-3.0](LICENSE). The fonts are under the SIL Open Font License (`assets/fonts/OFL-*.txt`), `reference/web/vendor` is from [foliate-js](https://github.com/johnfactotum/foliate-js) under MIT.
