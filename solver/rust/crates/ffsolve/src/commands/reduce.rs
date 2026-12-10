//! `ffsolve reduce <level> | --all` (Program.cs `Reduce`): the models the
//! analysis proves immobile, per level.

use std::sync::Arc;

use ff_physics::Corpus;
use ff_search::level_reduction::LevelReduction;

use crate::cli::{CommandResult, has_flag, pad_left, pad_right};
use crate::{errln, outln};

pub(crate) fn reduce(corpus: &Corpus, args: &[String]) -> CommandResult {
    let levels: Vec<String> = if has_flag(args, "--all") {
        corpus.level_names()?.to_vec()
    } else if args.len() > 1 {
        vec![args[1].clone()]
    } else {
        Vec::new()
    };

    if levels.is_empty() {
        errln!("reduce needs a level name, or --all");
        return Ok(2);
    }

    outln!(
        "{} {} {} {}  frozen by analysis",
        pad_right("level", 14),
        pad_left("models", 6),
        pad_left("mutable", 8),
        pad_left("mobile", 7)
    );
    outln!("{}", "-".repeat(64));

    for name in &levels {
        if !corpus.has_level(name) {
            continue;
        }

        let level = Arc::new(corpus.load_level(name)?);
        let reduction = LevelReduction::verified(&level, corpus.try_read_solution(name).as_deref())?;
        let frozen = if reduction.frozen_models.is_empty() {
            "-".to_string()
        } else {
            reduction.frozen_models.iter().map(|m| m.to_string()).collect::<Vec<_>>().join(",")
        };
        outln!(
            "{} {} {} {}  {frozen}",
            pad_right(name, 14),
            pad_left(&level.model_count().to_string(), 6),
            pad_left(&level.mutable_models.len().to_string(), 8),
            pad_left(&reduction.mobile_models.len().to_string(), 7)
        );
    }

    Ok(0)
}
