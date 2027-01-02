# Traducteur

Select a text in any window, press a key, and its translation shows on the island. A page in the control center translates what you type. It's free, needs no account or key, and your texts stay on your computer: the translation models of Firefox do the work there. A plugin for [Mochi](https://github.com/DavidutzDev/mochi).

Created by [Xonex5](https://github.com/Xonex5).

## Features

- `mochi ipc traducteur selection` translates the text selected in the window you're in. The island shows the translation for 20 seconds, with a Copy button and an Edit button that opens it on the page. The time stops while the pointer is on it.
- 58 languages, in any combination. The plugin detects the one a text is in.
- It works both ways. You set two languages: a text goes into the first, or into the second when it's already in the first.
- The page in the control center: type on the left and press Enter, the translation shows on the right. Shift+Enter starts a new line. The languages are set there too, with the one your text is in when it was detected wrong. The list has a search that takes a language's name in English, its own name or its code: `German`, `Deutsch` or `de`. Enter picks the first one it finds, and the arrows go to another.
- A Traducteur card in the control center, with a button that translates the selection.
- With [Text copier](https://github.com/Xonex5/mochi-text-copier), the notice that says what was copied gets a Translate button, for text in pictures and videos.

## How it translates

[`fxtranslate`](https://crates.io/crates/fxtranslate) runs the models that Firefox translates pages with. They don't need a graphics card. On a Core i5-9400F, a 2019 desktop processor, a sentence takes 0.1 seconds and a text of 9,000 characters takes 4.

There is one model from each language into English and one back, so German into French goes through English. The plugin downloads a model the first time a text needs it, 12 to 45 MB each, and the island says how far the download is. After that it works without a network. The models are in `~/.local/share/traducteur`, about 35 MB each, and `mochi ipc traducteur status` lists them. Delete a folder there to get its space back.

[`models/catalog.tsv`](models/catalog.tsv) fixes the version of every model, with the SHA-256 the plugin checks before it uses one. The files are in [a release of this repository](https://github.com/Xonex5/mochi-traducteur/releases/tag/models-1), since Mozilla's server is meant for Firefox.

## What leaves your computer

Nothing you translate. The only requests are the downloads of the models from GitHub, which tell it the languages you use.

The plugin never logs or saves the texts. The page's last text stays in memory until Mochi restarts, or until you clear it.

## With Claude Code instead

The models are good at plain sentences and poor at slang and wordplay. If you have [Claude Code](https://claude.com/claude-code) and a paid plan, `engine = "claude"` has it translate. Your texts then go to Anthropic and count toward your plan, and a translation takes 2 seconds, or 4 for a text already in your first language.

## Requirements

- `curl` to download the models.
- `wl-paste` to read the selection.
- The clipboard module, or `wl-copy` when that module is off.
- To build it, Rust and a C++17 compiler. Without the C++ compiler the plugin still builds, and translates more slowly.

## Installation

It needs Mochi 0.5.0 or newer. The last version for Mochi 0.4.8 is commit `666d860`.

List the plugin in `~/.config/mochi/plugins.toml`:

```toml
[plugins.traducteur]
source = "git:github.com/Xonex5/mochi-traducteur"
```

In `~/.config/mochi/config.toml`, add `"traducteur"` to `modules`. The settings panel keeps its own copy of `modules` in `~/.config/mochi/changes.toml`: when that file has one, turn the plugin on in the panel instead. Then build and load it:

```sh
mochi plugins install traducteur
```

This also compiles the page into a `mochi-ui` of your own, which takes a few minutes the first time. That page only builds for the Mochi version it was made for, 0.5.6 now. After a Mochi update, run `mochi plugins update traducteur`. The page for Mochi 0.5.0 is commit `6b90a39`. Without a build for your version a simpler page shows, which is different in this:

- Click the field to type in it. Ctrl+Enter translates, and Enter starts a new line.
- In the list of languages, Enter picks the first one found. The arrows do nothing, and Back returns to the text.
- The mouse can't select the translation. Copy copies all of it.
- The field doesn't scroll by itself past its 18th line, and it can't show a text written from right to left, like Hebrew or Arabic, once it is longer than a line. It is translated right all the same.

Bind the selection to a key on Hyprland:

```ini
bind = SUPER, Y, exec, mochi ipc traducteur selection
```

With a Lua config:

```lua
hl.bind("SUPER + Y", hl.dsp.exec_cmd("mochi ipc traducteur selection"))
```

## Actions

```sh
mochi ipc traducteur selection        # translate the selection, on the island
mochi ipc traducteur clipboard        # the same with the text you copied last
mochi ipc traducteur show Good day    # the same with this text
mochi ipc traducteur text Good day    # print the translation instead
mochi ipc traducteur copy             # copy the last translation
mochi ipc traducteur cancel           # stop, and close the translation on the island
mochi ipc traducteur into fr          # the first language
mochi ipc traducteur other en         # the one for texts already in the first
mochi ipc traducteur status           # the languages, the models here, what is missing
```

`status` lists the language codes. The views use the others: `start`, `page`, `expand`, `from`, `list` and `pick`.

## Settings

```toml
[module.traducteur]
# Who translates. firefox runs the models of Firefox on this computer: it's free
# and your texts stay here. claude sends them to Claude Code, which needs a paid
# plan and writes better, most of all for slang.
# engine = "firefox"
# The model Claude Code translates with. haiku uses less of your plan, takes as
# long, and now and then gives a text back untranslated.
# claude_model = "sonnet"
# The longest text it takes, in characters.
# max_characters = 10000
```

## Limits

- A word or two is often not enough to detect a language, and neighbours like Slovak and Czech or Malay and Indonesian get mixed up. In a test on 100 real sentences in each language, it was right 98% of the time for 12 large ones, like German and Arabic, and 84% for all of them. The sentences came from Tatoeba, which also trained the model, so expect a little less. Your two languages count for more, and the page has a From button.
- Between two languages other than English, a word with two meanings in English can take the wrong one: German "frei" for a room came out as French "gratuite".
- A few programs don't share their selection. Copy the text there, then use `clipboard`.

## Tests

`cargo test` runs without a network, with stand-ins for every program. This one downloads four models, 120 MB, and translates with them:

```sh
cargo test --release -- --ignored
```

The tests of the native page need the GPUI that Mochi builds with, from a clone of Mochi:

```sh
cd ui
cargo test --config 'patch.crates-io.gpui.path="/path/to/mochi/vendor/gpui"' \
  --config 'patch.crates-io.gpui-macros.path="/path/to/mochi/vendor/gpui-macros"'
```

`models/update.py` writes the catalog again from Firefox's current list, and says how to publish the models it names.

## Licences

The plugin is under the [MIT licence](LICENSE). What it uses has its own:

- The translation models, by Mozilla and the [Bergamot project](https://browser.mt), are under the [MPL 2.0](https://www.mozilla.org/MPL/2.0/), as is `fxtranslate`.
- `models/lid.176.ftz`, the [language identification model](https://fasttext.cc/docs/en/language-identification.html) of fastText, is under [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/).

This plugin isn't made or endorsed by Mozilla.
