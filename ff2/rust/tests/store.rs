//! Solution files: what replaces what, and what is refused. A stored solution or bound is the
//! result of hours, so nothing may overwrite it with a worse or a wrong one.

mod common;

use common::corridor;
use ff2solve::level::{Dir, Level};
use ff2solve::solution::{self, Move};
use ff2solve::store::{self, Effort, Record};
use std::path::PathBuf;

/// An empty folder of its own for a test, gone at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ff2solve-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn moves(text: &str) -> Vec<Move> {
    solution::parse(text).unwrap()
}

#[test]
fn text_of_a_solution() {
    let text = "0LLU 1RRD 0L";
    let all = moves(text);
    assert_eq!(all.len(), 7);
    assert_eq!((all[2], all[3]), ((0, Dir::Up), (1, Dir::Right)));
    assert_eq!(solution::format(&all), text);
    // Spaces and lines mean nothing, and a number may be repeated.
    assert_eq!(moves("0L0L\nU 1R\r\nRD0 L"), all);
    assert_eq!(moves(""), []);
    assert!(solution::parse("L").is_err(), "a move without a critter");
    assert!(solution::parse("0X").is_err());
    assert!(solution::parse("0l").is_err());
}

#[test]
fn verify_says_what_is_wrong() {
    let level = corridor();
    let verify = |text: &str| solution::verify(&level, &moves(text));
    let v = verify("0RRRR").unwrap();
    assert_eq!((v.moves, v.stars), (4, 1));
    assert_eq!(verify("0LLL").unwrap().stars, 0);
    for (text, error) in [
        ("0R", "not solved at the end"),
        ("0U", "move 1 of 1 (0U): blocked"),
        ("0RRRRR", "move 4 of 5 (0R): solved too early"),
        ("0R 1R", "move 2 of 2 (1R): no such critter"),
        ("", "not solved at the end"),
    ] {
        assert_eq!(verify(text).unwrap_err(), error, "{text}");
    }
}

#[test]
fn only_better_solutions_and_higher_bounds_are_stored() {
    let folder = Folder::new("record");
    let (dir, level) = (&folder.0, corridor());
    let read = || store::read(dir, &level).unwrap();
    let store = |text: &str, at_least, effort| {
        store::record(dir, &level, &moves(text), at_least, effort).unwrap()
    };
    assert_eq!(read(), Record::default());
    let effort = |stored| {
        Some(Effort {
            stored,
            ..Effort::default()
        })
    };

    // The star counts before the number of moves.
    assert!(store("0LLL", 0, None));
    assert_eq!((read().stars, read().complete(&level)), (0, false));
    assert!(store("0LRRRRR", 0, None));
    assert_eq!((read().moves.len(), read().stars), (6, 1));
    assert!(!store("0LLL", 0, None), "fewer stars");
    assert!(!store("0LRLRRRRR", 0, None), "longer");
    assert!(!store("0RLRRRR", 0, None), "no shorter");
    assert_eq!(read().moves, moves("0LRRRRR"));

    // A bound comes with its search, and neither goes back.
    assert!(store("", 2, effort(10)));
    assert!(!store("", 1, effort(20)), "lower");
    assert!(!store("", 2, effort(30)), "the same again");
    assert_eq!(
        (read().at_least, read().effort),
        (2, effort(10)),
        "the first search stays"
    );
    assert!(!read().proven(&level));
    assert!(store("0RRRR", 4, None));
    let r = read();
    assert!(r.proven(&level) && r.moves == moves("0RRRR"));
    let text = std::fs::read_to_string(dir.join("007_Corridor.txt")).unwrap();
    assert!(text.contains("at least: 4 (proven"), "{text}");

    assert!(store::forget_bound(dir, &level).unwrap());
    assert!(!store::forget_bound(dir, &level).unwrap());
    let r = read();
    assert_eq!((r.moves, r.at_least, r.effort), (moves("0RRRR"), 0, None));
}

/// The date changes with a higher bound and with a proof, and with nothing else.
#[test]
fn proofs_and_bounds_are_dated() {
    let folder = Folder::new("dates");
    let (dir, level) = (&folder.0, corridor());
    let path = dir.join(store::file_name(&level));
    let day = || store::read(dir, &level).unwrap().recorded;
    let store =
        |text: &str, at_least| store::record(dir, &level, &moves(text), at_least, None).unwrap();
    let (today, old) = (Some(store::today()), Some("2001-02-03".to_string()));
    // Makes the file look as if written long ago.
    let age = || {
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace(&store::today(), "2001-02-03")).unwrap();
        assert_eq!(day(), old);
    };

    store("0LRRRRR", 0);
    assert_eq!(day(), None, "a solution alone has no date");
    store("", 2);
    assert_eq!(day(), today);
    age();
    assert!(!store("0RLRRRR", 1), "nothing new");
    assert!(store::reorder(dir, &level, &moves("0RLRRRR")).unwrap());
    assert_eq!(day(), old);
    // The first search on record for a known bound is no news.
    let effort = Some(Effort::default());
    assert!(store::record(dir, &level, &[], 2, effort).unwrap());
    assert_eq!(day(), old);
    assert!(store("0RRRR", 0), "shorter, but not proven");
    assert_eq!(day(), old);
    store("", 4);
    assert_eq!(day(), today);
    age();
    assert!(!store("0RRRR", 4), "the same proof again");
    assert_eq!(day(), old);

    // A wrong date is an error, and a file without one can be read.
    let text = std::fs::read_to_string(&path).unwrap();
    let line = "recorded: 2001-02-03\n";
    assert!(text.contains(line), "{text}");
    std::fs::write(&path, text.replace(line, "recorded: long ago\n")).unwrap();
    assert!(store::read(dir, &level).is_err());
    std::fs::write(&path, text.replace(line, "")).unwrap();
    assert_eq!(day(), None);

    std::fs::write(&path, &text).unwrap();
    assert!(store::forget_bound(dir, &level).unwrap());
    assert_eq!(day(), None);
}

/// A solution as short as the bound known before is proven the day it is found.
#[test]
fn a_solution_that_meets_the_bound_is_a_proof_of_that_day() {
    let folder = Folder::new("meets");
    let (dir, level) = (&folder.0, corridor());
    store::record(dir, &level, &moves("0LRRRRR"), 4, None).unwrap();
    let path = dir.join(store::file_name(&level));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace(&store::today(), "2001-02-03")).unwrap();
    store::record(dir, &level, &moves("0RRRR"), 0, None).unwrap();
    let r = store::read(dir, &level).unwrap();
    assert!(r.proven(&level));
    assert_eq!(r.recorded, Some(store::today()));
}

#[test]
fn another_order_replaces_only_the_order() {
    let folder = Folder::new("reorder");
    let (dir, level) = (&folder.0, corridor());
    let reorder = |text: &str| store::reorder(dir, &level, &moves(text));
    store::record(dir, &level, &moves("0LRRRRR"), 3, None).unwrap();
    assert!(!reorder("0LRRRRR").unwrap(), "the same");
    assert!(reorder("0RLRRRR").unwrap());
    let r = store::read(dir, &level).unwrap();
    assert_eq!(
        (r.moves.clone(), r.stars, r.at_least),
        (moves("0RLRRRR"), 1, 3)
    );
    for text in ["0RRRR", "0LRLRRRRR", "0LLL", "0RRRRRR", "0R", ""] {
        assert!(reorder(text).is_err(), "{text}");
    }
    assert_eq!(store::read(dir, &level).unwrap(), r);
}

#[test]
fn wrong_results_are_refused() {
    let folder = Folder::new("refuse");
    let (dir, level) = (&folder.0, corridor());
    let store = |level: &Level, text: &str, at_least| {
        store::record(dir, level, &moves(text), at_least, None)
    };
    store(&level, "0LRRRRR", 0).unwrap();
    let before = store::read(dir, &level).unwrap();
    assert!(store(&level, "0R", 0).is_err(), "solves nothing");
    // A bound above a known solution means a mistake somewhere.
    assert!(store(&level, "", 7).is_err());
    assert_eq!(store::read(dir, &level).unwrap(), before);

    // A file that cannot be read is no reason to begin a new one.
    let path = dir.join(store::file_name(&level));
    for damaged in ["", "moves: 5\nstars: many\n\n0R\n", "at least: 3\n\n0RX\n"] {
        std::fs::write(&path, damaged).unwrap();
        assert!(store::read(dir, &level).is_err(), "{damaged}");
        assert!(store(&level, "0RRRR", 0).is_err(), "{damaged}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
    }
    std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    assert!(store(&level, "0RRRR", 0).is_err(), "not a text");
}
