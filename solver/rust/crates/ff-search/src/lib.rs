//! Fish Fillets search: a 1:1 port of `solver/src/FishFillets.Search` (A*,
//! state store, heuristics, stuck detection, window optimiser, solution
//! diff/smoother). See `solver/rust/README.md`.

pub mod corridor;
pub mod exit_heuristic;
pub mod layer_search;
pub mod level_reduction;
pub mod relaxed_distance;
pub mod solver;
pub mod solver_key;
pub mod stuck_analysis;
pub mod stuck_detector;
pub mod tutorial;
pub mod work_heuristic;

pub mod solution_diff;
pub mod solution_smoother;
pub mod solution_trace;

pub mod site_scheduler;
pub mod window_optimizer;

pub mod bucket_queue;
pub mod growth_estimate;
pub mod item_symmetry;
pub mod layout_table;
pub mod linux_memory;
pub mod memory_guard;
pub mod memory_status;
pub mod position_table;
pub mod state_key_codec;
pub mod state_key_edit;
pub mod state_set;
pub mod state_store;
pub mod thread_clock;
