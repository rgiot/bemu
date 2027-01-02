//! WinAPE's database of pokes ([`bemu::poke_games`]), from its download to six games played with one of its
//! pokes: each is led from its disc into a game by its CSL script, recognised in memory, given five lives
//! then unlimited ones by the commands of the Pokes window, and left alone. Its player dies and loses a
//! life, none while the poke is held, and one again once it is not.
//!
//! ```text
//! cargo test --test it poke_games:: -- --ignored
//! ```

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bemu::commands::{Arg, Command, CommandTarget};
use bemu::csl_runner::{CslRunner, Progress};
use bemu::motherboard::Precision;
use bemu::poke_games::PokeGames;

/// A game, and what is looked at in it.
struct Played {
    /// Its name in the database.
    name: &'static str,
    /// Whether the database knows it in memory: the texts of a copy may be packed.
    known: bool,
    /// Its script, from the repository's root, and the archive of its disc when the repository has it not.
    script: &'static str,
    archive: Option<&'static str>,
    /// The poke of its number of lives, where that is, and the one that makes them unlimited.
    lives: &'static str,
    at: usize,
    unlimited: &'static str,
}

/// The database, downloaded by the command as the window's button does (once for all the tests).
fn database() -> PokeGames {
    static GAMES: OnceLock<PokeGames> = OnceLock::new();
    GAMES
        .get_or_init(|| {
            let folder =
                std::env::temp_dir().join(format!("bemu_poke_games_{}", std::process::id()));
            std::env::set_var("BEMU_CONFIG_DIR", &folder);
            let mut host = CslRunner::new(&folder);
            Command::new("poke-games-download")
                .unwrap()
                .execute(&mut host)
                .expect("downloaded");
            let games = host.settings().unwrap().poke_games.clone();
            // (the one kept is the one a next start reads)
            assert_eq!(PokeGames::default().all(), games.all());
            std::fs::remove_dir_all(&folder).unwrap();
            games
        })
        .clone()
}

/// The folder with the disc of `game`: its script's, or one its archive is unpacked in.
fn folder(game: &Played, script: &Path) -> PathBuf {
    let Some(url) = game.archive else {
        return script.parent().unwrap().to_owned();
    };
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/games");
    let file = folder.join(url.rsplit('/').next().unwrap());
    if !file.exists() {
        std::fs::create_dir_all(&folder).unwrap();
        let mut bytes = Vec::new();
        let answer = ureq::get(url).call().expect("the game's archive");
        std::io::Read::read_to_end(&mut answer.into_reader(), &mut bytes).unwrap();
        std::fs::write(&file, bytes).unwrap();
    }
    zip::ZipArchive::new(std::fs::File::open(&file).unwrap())
        .unwrap()
        .extract(&folder)
        .unwrap();
    folder
}

/// A game being played, by a player that does nothing.
struct Desk {
    runner: CslRunner,
    at: usize,
}

impl Desk {
    fn run(&mut self, id: &str, arg: Option<String>) {
        let command = match arg {
            Some(arg) => Command::with_arg(id, Arg::Text(arg)),
            None => Command::new(id),
        };
        command
            .unwrap()
            .execute(&mut self.runner)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
    }

    fn lives(&self) -> u8 {
        self.runner.motherboard().ram_banks()[self.at / 0x4000][self.at % 0x4000]
    }

    /// A second of the CPC, or less: until the count of the lives moves.
    fn second(&mut self) {
        let (before, clock) = (
            self.lives(),
            self.runner.motherboard().t_state_counter().value(),
        );
        while self.lives() == before
            && self.runner.motherboard().t_state_counter().value() < clock + 4_000_000
        {
            self.runner.motherboard_mut().execute_next_opcode_no_video();
        }
    }

    /// Whether a life is lost in the next `seconds`.
    fn loses_a_life(&mut self, seconds: usize) -> bool {
        let before = self.lives();
        (0..seconds).any(|_| {
            self.second();
            // (Bomb Jack has the other player's count there for a moment, at each death)
            while self.lives() != before {
                let now = self.lives();
                self.second();
                if self.lives() == now {
                    assert_eq!(now, before - 1);
                    return true;
                }
            }
            false
        })
    }
}

fn unlimited_lives(game: &Played) {
    let games = database();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join(game.script);
    let mut runner = CslRunner::new(std::env::temp_dir());
    runner.take_no_screenshots();
    runner.set_precision(Precision::Nop);
    runner
        .start_text(
            &std::fs::read_to_string(&script).unwrap(),
            folder(game, &script),
        )
        .expect("the script starts");
    while !matches!(
        runner.advance(1_000_000).expect("the script runs"),
        Progress::Done(_)
    ) {}

    let running = games.running(runner.motherboard()).map(|game| &*game.name);
    assert_eq!(running, game.known.then_some(game.name));
    runner.settings_mut().unwrap().poke_games = games;
    // (the game is said when it is not known to be there)
    let named = |poke: &str| {
        if game.known {
            poke.to_owned()
        } else {
            format!("{} > {poke}", game.name)
        }
    };

    let mut desk = Desk {
        runner,
        at: game.at,
    };
    desk.run(
        "poke-game-once",
        Some(named(&format!("{} = 5", game.lives))),
    );
    assert_eq!(desk.lives(), 5);
    assert!(
        desk.loses_a_life(60),
        "{}: it does not lose a life by itself",
        game.name
    );
    desk.run("poke-game-hold", Some(named(game.unlimited)));
    assert!(
        !desk.loses_a_life(60),
        "{}: a life lost with the poke",
        game.name
    );
    desk.run("pokes-clear", None);
    assert!(
        desk.loses_a_life(60),
        "{}: no life lost without the poke",
        game.name
    );
}

macro_rules! played {
    ($($(#[$note:meta])* $test:ident: $name:literal $known:literal, $script:literal from $archive:expr,
        $lives:literal at $at:literal, $unlimited:literal;)*) => {$(
        $(#[$note])*
        #[test]
        #[ignore = "downloads WinAPE's pokes"]
        fn $test() {
            unlimited_lives(&Played {
                name: $name,
                known: $known,
                script: $script,
                archive: $archive,
                lives: $lives,
                at: $at,
                unlimited: $unlimited,
            });
        }
    )*};
}

played! {
    arkanoid_is_not_over: "Arkanoid" false, "validation/games/arkanoid/arkanoid.csl" from None,
        "1P: Lives" at 0xb7d4, "1P: Unlimited Lives";
    bomb_jack_is_not_over: "Bomb Jack" true, "validation/games/bombjack/bombjack.csl" from None,
        "CP: Lives" at 0x2f59, "BP: Unlimited Lives";
    gryzor_is_not_over: "Gryzor" true, "validation/games/gryzor/gryzor.csl" from None,
        "CP: Lives" at 0x2d7, "BP: Unlimited Lives";
    commando_is_not_over: "Commando" true, "games/commando.csl"
        from Some("https://ftp.nvg.ntnu.no/pub/cpc/games/arcade/commando.zip"),
        "Lives" at 0xef66, "Unlimited Lives";
    exolon_is_not_over: "Exolon" true, "games/exolon.csl"
        from Some("https://ftp.nvg.ntnu.no/pub/cpc/games/arcade/exolon.zip"),
        "Lives" at 0x1bd4, "Unlimited Lives";
    green_beret_is_not_over: "Green Beret" true, "games/green-beret.csl"
        from Some("https://ftp.nvg.ntnu.no/pub/cpc/games/arcade/greenber.zip"),
        "Lives" at 0xe39, "Unlimited Lives";
}
