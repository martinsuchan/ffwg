//! Port of `ItemSymmetry.cs`: which mobile items are interchangeable (docs/022).

use ff_physics::{Dir, GoalKind, Level, Weight};

/// Which mobile items are interchangeable: physically identical, so that two
/// states differing only in which of them stands where are the same state
/// (docs/022).
///
/// Every model has its own slot in the state key, so a room whose two identical
/// gems have traded places is stored twice and searched twice. Sorting the
/// positions within each class of identical items makes the key canonical and
/// merges them.
///
/// **Identical** means everything the physics reads from a model's definition:
/// kind, shape (the same marks in the same order), weight, power, declared
/// facing; and no goal, no plug, not a fish. Frozen models are not in the mobile
/// set at all. The micro-level and fuzzer check `SymmetrySound` verifies that the
/// physics really does not care which of them is which.
pub struct ItemSymmetry;

/// The identity of an item class (C# builds it as a string; a tuple compares the same).
#[derive(PartialEq, Eq)]
struct ClassKey<'a> {
    kind: &'a str,
    weight: Weight,
    power: Weight,
    is_left: bool,
    mark_x: &'a [i8],
    mark_y: &'a [i8],
}

impl ItemSymmetry {
    /// Classes of interchangeable slots, as indices into `mobile`; only classes
    /// with at least two members, in the order their first member appears (C#'s
    /// `Dictionary` enumerates in insertion order when nothing is removed).
    pub fn classes(level: &Level, mobile: &[usize]) -> Vec<Vec<usize>> {
        let mut classes: Vec<(ClassKey<'_>, Vec<usize>)> = Vec::new();
        for (n, &model) in mobile.iter().enumerate() {
            let def = &level.models[model];
            if def.is_alive || def.goal != GoalKind::No || def.out_dir != Dir::No {
                continue;
            }

            let key = ClassKey {
                kind: &def.kind,
                weight: def.weight,
                power: def.power,
                is_left: def.is_left,
                mark_x: &def.shape.mark_x,
                mark_y: &def.shape.mark_y,
            };
            match classes.iter_mut().find(|(k, _)| *k == key) {
                Some((_, members)) => members.push(n),
                None => classes.push((key, vec![n])),
            }
        }

        classes.into_iter().filter(|(_, c)| c.len() > 1).map(|(_, c)| c).collect()
    }
}
