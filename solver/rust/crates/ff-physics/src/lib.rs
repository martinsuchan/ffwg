//! Fish Fillets puzzle rules: a 1:1 port of `solver/src/FishFillets.Physics`
//! (C#/.NET 11) - see `solver/rust/README.md`.
//!
//! The data model: [`Level`] (immutable, shared via `Arc` by every Room),
//! [`Shape`], [`ModelState`] / [`ModelDef`] / [`UnitDef`], the level JSON
//! schema ([`LevelJson`], [`LevelLoader`]), the `.lvl` format ([`LvlFormat`])
//! and the corpus on disk ([`Corpus`]). The rules: [`Room`] (the engine, with
//! its round pipeline, gravity, rules, fast path and state keys),
//! [`RoomSnapshot`], the scratch arenas and [`SolutionValidator`].
//!
//! Errors are [`Error`] with the C# exception messages verbatim.

pub mod corpus;
pub mod enums;
pub mod error;
pub mod level;
pub mod level_data;
pub mod lvl_format;
pub mod model_state;
pub mod room;
#[doc(hidden)]
pub mod scratch;
pub mod shape;
pub mod solution_validator;

pub use corpus::{Corpus, LevelPlace};
pub use enums::{Action, Dir, GoalKind, Weight};
pub use error::{Error, Result};
pub use level::Level;
pub use level_data::{LevelJson, LevelLoader, ModelJson};
pub use lvl_format::{LvlFile, LvlFormat};
pub use model_state::{ModelDef, ModelState, UnitDef};
pub use room::{Room, RoomSnapshot};
pub use shape::Shape;
pub use solution_validator::{SolutionResult, SolutionValidator};
