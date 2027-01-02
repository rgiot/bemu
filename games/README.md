# The games the Android app lists

100 well-known games of the CPC that bemu was tried with. The list is a choice, not a ranking. **The games are not here**: the
list says where the archives that keep them ([NVG](https://ftp.nvg.ntnu.no/pub/cpc/), [CPCRulez](https://cpcrulez.fr)) have their discs.

| | |
|---|---|
| `list/games.json` | The games: names, who published them and when, where their discs are, and the keys the app adds to its touch controls. It is packaged in the app |
| `ID.csl` | The CSL script that leads a game from its disc to its picture |
| `pictures/ID.webp` | That picture. The app downloads it from the master branch |

## Making the pictures again

```sh
cargo build --release
tools/games.py              # all of them
tools/games.py gryzor elite # these two
```

The discs are fetched once, slowly, in `target/games/`. Never commit them.

## Adding a game

1. Add it to `list/games.json`: `title`, `id` (its files' name), `names` (other titles), `by`, `year`, `files` (a disc each, or an archive
   with its discs). `keys` are buttons added to the touch controls, and `trainer` those
   that the trainer of the disc asks for ("infinite lives? Y/N") or uses during the game. They are named after the English keyboard. `stick` is for a game that reads no joystick: the key each direction and `fire` hold.
2. Write its script. The example `playable` does it from the keys to press (see the top of
   [`playable.rs`](../crates/bemu-commands/examples/playable.rs)), and says whether the game then reacts to the joystick or to the keys.
3. Run `tools/games.py ID`, and look at the picture.

## What was checked

Each game starts from its disc and gets to what its picture shows, in bemu run by a script. That does not say that it
can be finished, nor that it was played on a phone.
