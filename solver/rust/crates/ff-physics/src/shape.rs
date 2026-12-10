//! Port of `Shape.cs`.

use std::collections::HashSet;

use crate::error::{Error, Result};

/// A model's occupied cells, relative to its anchor. Port of
/// legacy/src/level/Shape.cpp (web/src/game/Shape.ts): parses the ASCII-art
/// strings addModel() takes in models.lua - `X` occupied, `.` empty, `\n` next
/// row.
///
/// NOTE: [`Shape::w`]/[`Shape::h`] are the bounding box of the `X` marks only
/// (the largest column/row that actually holds an `X`), not the raw string's
/// row length - trailing `.`-padding doesn't count. Matches the original exactly
/// (Shape::Shape only advances max_x/max_y on an 'X'). A shape without any `X`
/// has `w == h == 0`.
///
/// Marks are stored once per model at level build and never re-parsed, so this
/// is the only place shape strings are touched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    /// Cell offsets from the anchor, as parallel (dx, dy) arrays in string
    /// order (row by row, left to right).
    pub mark_x: Box<[i8]>,
    pub mark_y: Box<[i8]>,
    pub w: i32,
    pub h: i32,
    /// The marks with no mark directly below them (the shape's lower edge, per
    /// column), in mark order. While every mark is inside the room, the cell
    /// below any other mark is this model's own, so a support test needs only
    /// these.
    pub bottom_x: Box<[i8]>,
    pub bottom_y: Box<[i8]>,
}

impl Shape {
    /// Parses an ASCII-art shape. Errors (C# `InvalidDataException`) on any
    /// character other than `X`, `.`, `\n` (`"bad shape char 'c'"`) and on a
    /// mark beyond column/row 127 (`"shape mark out of sbyte range at (x,y)"`).
    pub fn new(shape: &str) -> Result<Shape> {
        let count = shape.chars().filter(|&c| c == 'X').count();
        let mut mark_x = Vec::with_capacity(count);
        let mut mark_y = Vec::with_capacity(count);

        let (mut x, mut y, mut max_x, mut max_y) = (0i32, 0i32, -1i32, -1i32);
        for c in shape.chars() {
            match c {
                '\n' => {
                    y += 1;
                    x = 0;
                }
                'X' => {
                    if x > i8::MAX as i32 || y > i8::MAX as i32 {
                        return Err(Error::invalid_data(format!("shape mark out of sbyte range at ({x},{y})")));
                    }

                    mark_x.push(x as i8);
                    mark_y.push(y as i8);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                    x += 1;
                }
                '.' => x += 1,
                _ => return Err(Error::invalid_data(format!("bad shape char '{c}'"))),
            }
        }

        // The marks with no mark of their own directly below: the only cells
        // whose downward neighbour can be something other than this model.
        let marks: HashSet<(i32, i32)> = mark_x.iter().zip(&mark_y).map(|(&mx, &my)| (mx as i32, my as i32)).collect();
        let mut bottom_x = Vec::new();
        let mut bottom_y = Vec::new();
        for m in 0..count {
            if !marks.contains(&(mark_x[m] as i32, mark_y[m] as i32 + 1)) {
                bottom_x.push(mark_x[m]);
                bottom_y.push(mark_y[m]);
            }
        }

        Ok(Shape {
            mark_x: mark_x.into_boxed_slice(),
            mark_y: mark_y.into_boxed_slice(),
            w: max_x + 1,
            h: max_y + 1,
            bottom_x: bottom_x.into_boxed_slice(),
            bottom_y: bottom_y.into_boxed_slice(),
        })
    }

    /// C# `MarkCount`: the number of occupied cells.
    #[inline(always)]
    pub fn mark_count(&self) -> usize {
        self.mark_x.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_marks_and_bounding_box() {
        let s = Shape::new("X...\nX...\nXXXX\nX..X\nX..X\n").unwrap();
        assert_eq!(s.mark_count(), 10);
        assert_eq!((s.w, s.h), (4, 5));
        assert_eq!(&s.mark_x[..4], &[0, 0, 0, 1]);
        assert_eq!(&s.mark_y[..4], &[0, 1, 2, 2]);
        // Bottom edge: (1,2),(2,2) under nothing of their own, then (0,4),(3,4).
        let bottom: Vec<(i8, i8)> = s.bottom_x.iter().copied().zip(s.bottom_y.iter().copied()).collect();
        assert_eq!(bottom, [(1, 2), (2, 2), (0, 4), (3, 4)]);
    }

    #[test]
    fn trailing_dots_do_not_count() {
        let s = Shape::new("X..\n...\n").unwrap();
        assert_eq!((s.w, s.h), (1, 1));
        let empty = Shape::new("...\n").unwrap();
        assert_eq!((empty.w, empty.h, empty.mark_count()), (0, 0, 0));
    }

    #[test]
    fn rejects_bad_chars_and_wide_shapes() {
        assert_eq!(Shape::new("X\r\n").unwrap_err().to_string(), "bad shape char '\r'");
        assert_eq!(Shape::new("Xa").unwrap_err().to_string(), "bad shape char 'a'");
        let wide = format!("{}X", ".".repeat(128));
        assert_eq!(Shape::new(&wide).unwrap_err().to_string(), "shape mark out of sbyte range at (128,0)");
        assert!(Shape::new(&format!("{}X", ".".repeat(127))).is_ok());
    }
}
