# Games for several CPCs linked by their printer ports

Three games that several CPCs play together, each over a link on the printer port. bemu has both links
(`crates/bemu-ext-link`); `tests/link.rs` plays each game on two machines, and `examples/link.rs` runs
several linked machines from a script of keys and saves their screens.

| Disc | Game | Link | Start |
|---|---|---|---|
| `shoulder_dash.dsk` | Shoulder Dash 99, basic version 1.1, Hage of Wizcat (1996, with the levels of Ze Meeting 99); 128K | Virtual Net 96 | `RUN"SD"`, then `1` or `2` for the levels |
| `power_tetris.dsk` | Power Tetris, Andreas Stroiczek, a listing of CPC Amstrad International (1990) | crossed cable | `RUN"PT"`, then `F` (colour monitor) or `G` (green) |
| `rubiks_race.dsk` | Rubik's Race 1.0, in Spanish (2026) | crossed cable | `RUN"RUBIK"` |

## The two links

They are two different wirings, and none of these games works on the other one.

- **Virtual Net 96** (Hage and Steve of Wizcat): a transistor in each CPC, its base on /STROBE (bit 7 of
  the printer port's latch), its collector on BUSY and, through a switch, on one wire shared by all the
  CPCs. A CPC that writes zero pulls the wire to zero for everybody, itself included; the wire is at one
  when nobody pulls. Any number of CPCs. The switch stays off until the program of the network runs: a CPC
  at BASIC's prompt would hold the wire at zero.
- **The crossed cable** ("The CPC Connection" of the Power Tetris article; Rubik's Race asks for the same
  wiring): D0 of each CPC on BUSY of the other, and the grounds together. Two CPCs, each reading only what
  the other writes.

Rubik's Race writes only D0, which the Virtual Net's transistor does not see. Power Tetris writes all the
bits, D0 and /STROBE alike, but each CPC must hear the other and not itself: on the wire of the Virtual Net
its two CPCs draw their wells and wait for ever (tried with `examples/link.rs`).

## What each game does with the link

- **Shoulder Dash.** Each CPC asks its dasher's name. `Space` on one CPC starts the game of all: that CPC
  pulls the wire for 36 ms and sends the map's name, then every CPC counts down a random number and, when
  it gets to zero, sends its dasher (the order they come in numbers them). Then the game runs in step on
  all, each sending its moves in its turn. The keys: the cursor keys to move, `K` on the menu shows them.
- **Power Tetris.** The joystick moves through the menus and its fire button chooses. `3 Players` or
  `4 Players` asks which CPC this one is (`CPC #1`, `CPC #2`: one of each), then the kind of game. `Start
  Game` on one CPC draws its wells and waits; the pieces fall once the other one has started too.
- **Rubik's Race.** `2` on each CPC. The first one waits ("Esperando oponente") with its D0 low; when the
  second one comes it shuffles the board, draws the pattern and sends both, 50 bytes; then each plays on
  its own and tells the other when it has won.

## The random numbers

Shoulder Dash orders the CPCs by a random number each draws from the Z80's R register when the game is
loaded. Two emulated CPCs started at the same microsecond and given the same keys are twins: they draw the
same number, send at the same microsecond, and each one, hearing only what it sends itself, believes it is
alone (the game then starts on each with one dasher, who wins). Real CPCs are never started together: the
tests start each one a third of a second after the one before, and `examples/link.rs` waits a random time
(of a seed) on each.

## Running them

Each player in their own bemu, on one computer or several (the manual's "Playing with other bemus"):

    bemu --vn96 --dsk validation/link/shoulder_dash.dsk --autorun --link-host
    bemu --vn96 --dsk validation/link/shoulder_dash.dsk --autorun --link-join

Switch the Virtual Net 96's device on once the game shows its menu.

The tests (long, so ignored by default); with `BEMU_LINK_SHOTS=folder` each also saves the screens of its
CPCs at each step:

    cargo test --features gui --test it link:: -- --include-ignored

Any game, by hand, with the tests' optimised build (`--help` gives the steps):

    cargo run --profile test --example link -- --link vn96 --disc validation/link/shoulder_dash.dsk \
        'type:RUN"SD\n' alone:6000 type:1 alone:20000 on 0:A 1:B all:Return wait:2000 \
        0:Space wait:6000 shot:game 0:Right:400 wait:300 shot:moved

    cargo run --profile test --example link -- --link cable --disc validation/link/power_tetris.dsk \
        'type:RUN"PT\n' alone:6000 type:F alone:16000 \
        all:Joy0Down all:Joy0Down all:Joy0Down all:Joy0Fire2 wait:1500 1:Joy0Down all:Joy0Fire2 wait:1500 \
        all:Joy0Fire2 wait:1500 0:Joy0Fire2 wait:1500 shot:one_waits 1:Joy0Fire2 wait:2500 shot:both_play

    cargo run --profile test --example link -- --link cable --disc validation/link/rubiks_race.dsk \
        'type:RUN"RUBIK\n' alone:12000 0:2 wait:500 shot:one_waits 1:2 wait:2500 shot:both_play

The CPCs run a tick each in turn, so that each sees the others to the microsecond: two of them take about
three times the time of a real one.
