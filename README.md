# Traducteur

Select a text in any window, press a key, and its translation shows on the island. A page in the control center translates what you type. DeepL translates once you give it your API key, and Claude Code does until then. A plugin for [Mochi](https://github.com/DavidutzDev/mochi).

Created by [Xonex5](https://github.com/Xonex5).

## Features

- `mochi ipc traducteur selection` translates the text selected in the window you're in. The island shows the translation for 20 seconds, with a Copy button and an Edit button that opens it on the page. The time stops while the pointer is on it.
- It works both ways. You set two languages: a text goes into the first, or into the second when it's already in the first.
- The page in the control center: type on the left and press Enter, the translation shows on the right. Shift+Enter starts a new line. The languages and the DeepL key are set there too.
- A Traducteur card in the control center, with a button that translates the selection.
- With [Text copier](https://github.com/Xonex5/mochi-text-copier), the notice that says what was copied gets a Translate button, for text in pictures and videos.

## Who translates

DeepL needs an API key from your account: make one at [deepl.com/your-account/keys](https://www.deepl.com/your-account/keys), then paste it on the page under **Add a DeepL key**. The plugin checks it with DeepL before keeping it, and the page shows how many characters of your plan are used.

Without a key, or when DeepL refuses the key, the language or has no characters left for you, the plugin runs `claude -p` if [Claude Code](https://claude.com/claude-code) is installed. It counts toward your Claude plan. A translation takes about 2 seconds, and twice that for a text already in your first language, since it has to be asked again. Under the translation, a line says why it wasn't DeepL.

The `engine` setting keeps it to only one of them.

## What leaves your computer

The text you translate goes to DeepL, or to Anthropic with Claude Code. Nothing goes before you ask, and typing on the page sends nothing until you press Enter. Languages picked on the page translate its text again.

The key is in `~/.local/state/mochi/traducteur.key`, which only your user can read. The plugin never logs or saves the texts. The page's last text stays in memory until Mochi restarts, or until you clear it.

## Requirements

- `curl` for DeepL, or Claude Code with a signed-in account.
- `wl-paste` to read the selection, and `xdg-open` for the link to your keys.
- The clipboard module, or `wl-copy` when that module is off.

## Installation

Put the plugin in your Mochi plugins directory, as `~/.config/mochi/plugins/traducteur`, and list it in `~/.config/mochi/plugins.toml`:

```toml
[plugins.traducteur]
source = "path:plugins/traducteur"
```

In `~/.config/mochi/config.toml`, add `"traducteur"` to `modules`. The settings panel keeps its own copy of `modules` in `~/.config/mochi/changes.toml`: when that file has one, turn the plugin on in the panel instead. Then build and load it:

```sh
mochi plugins install traducteur
```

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
mochi ipc traducteur other en-US      # the one for texts already in the first
mochi ipc traducteur status           # who translates, the languages, what is missing
```

`status` lists the language codes. The views use the others: `start`, `page`, `expand`, `key`, `forget-key` and `get-key`. Give the key on the page rather than with `mochi ipc traducteur key`, which would leave it in your shell's history.

## Settings

```toml
[module.traducteur]
# Who translates. auto is DeepL once it has your key, and Claude Code without
# one, when DeepL's characters are used up, or for a language DeepL refuses.
# deepl and claude use only that one.
# engine = "auto"
# The model Claude Code translates with. haiku uses less of your plan, takes as
# long, and now and then gives a text back untranslated.
# claude_model = "sonnet"
# The longest text it takes, in characters. A key pressed on a whole page
# selected by mistake won't use up your DeepL plan.
# max_characters = 10000
```

## Limits

- DeepL says what language a text is in only along with its translation. A text already in your first language goes to it twice, and counts twice.
- Of 69 test translations with Claude Code, haiku gave 2 back untranslated, and sonnet none.
- A few programs don't share their selection. Copy the text there, then use `clipboard`.

## Tests

`cargo test` runs without a network, with stand-ins for every program. This one asks DeepL about a made-up key and expects it refused:

```sh
cargo test -- --ignored
```
