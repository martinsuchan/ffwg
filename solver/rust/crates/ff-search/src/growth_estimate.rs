//! Port of `GrowthEstimate.cs`.

/// How fast an A* search grows with its bound: the factor its expansion count
/// multiplies by per +1 of f, measured over the end of a run (solver/docs/042).
/// An extrapolation, nothing more: real growth changes from layer to layer.
pub struct GrowthEstimate;

impl GrowthEstimate {
    /// The span measured over has to cover at least this many doublings of the expansion count...
    const MIN_RATIO: f64 = 8.0;

    /// ...and at least this many moves of f.
    const MIN_SPAN: i32 = 4;

    /// The per-move growth from marks (f, expansions when f was first reached),
    /// in rising f: from the last mark back to the nearest one at most an eighth
    /// of its count. 0 when the run is too short to tell.
    pub fn from_marks(marks: &[(i32, i64)]) -> f64 {
        if marks.len() < 2 {
            return 0.0;
        }

        let (last_f, last_e) = marks[marks.len() - 1];
        for &(f, e) in marks[..marks.len() - 1].iter().rev() {
            if e > 0 && e as f64 * Self::MIN_RATIO <= last_e as f64 {
                let span = last_f - f;
                return if span >= Self::MIN_SPAN { (last_e as f64 / e as f64).powf(1.0 / span as f64) } else { 0.0 };
            }
        }

        0.0
    }
}
