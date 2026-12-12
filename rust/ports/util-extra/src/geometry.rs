//! Rectangle helpers, ported from `src/util/geometry.c`.

/// A width/height pair (`struct mSize`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// An axis-aligned rectangle (`struct mRectangle`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rectangle {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rectangle {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Expands `self` to cover `add`, like `mRectangleUnion`.
    pub fn union_with(&mut self, add: &Self) {
        let mut x0 = self.x;
        let mut y0 = self.y;
        let mut x1 = self.x + self.width;
        let mut y1 = self.y + self.height;

        if add.x < x0 {
            x0 = add.x;
        }
        if add.y < y0 {
            y0 = add.y;
        }
        if add.x + add.width > x1 {
            x1 = add.x + add.width;
        }
        if add.y + add.height > y1 {
            y1 = add.y + add.height;
        }

        self.x = x0;
        self.y = y0;
        self.width = x1 - x0;
        self.height = y1 - y0;
    }

    /// Replaces `self` with the intersection with `add`, like `mRectangleIntersection`.
    ///
    /// Returns `false` (leaving `self` untouched) when the rectangles do not overlap on
    /// either axis, or `true` when they do. The C version has a pointer-equality
    /// short-circuit for `dst == add`; safe Rust cannot pass the same rectangle for
    /// both, so the case does not exist here.
    pub fn intersection(&mut self, add: &Self) -> bool {
        let Some(x) = axis_intersection(self.x, self.width, add.x, add.width) else {
            return false;
        };
        let Some(y) = axis_intersection(self.y, self.height, add.y, add.height) else {
            return false;
        };

        self.x = x[0];
        self.width = x[1] - x[0];
        self.y = y[0];
        self.height = y[1] - y[0];
        true
    }

    /// Centers `self` inside `reference`, like `mRectangleCenter`.
    pub fn center_in(&mut self, reference: &Self) {
        self.x = reference.x + (reference.width - self.width) / 2;
        self.y = reference.y + (reference.height - self.height) / 2;
    }
}

/// The C `SORT` macro operating on one axis: returns `[overlapStart, overlapEnd]`,
/// or `None` when the rectangles are disjoint on this axis.
fn axis_intersection(a0: i32, a_length: i32, b0: i32, b_length: i32) -> Option<[i32; 2]> {
    let mut high = if a0 < b0 { b0 } else { a0 };

    let a_end = a0 + a_length;
    let b_end = b0 + b_length;

    let mut end;
    if a_end < b_end {
        // a is entirely before b.
        if a_end <= b0 {
            return None;
        }
        if a_end < high {
            end = high;
            high = a_end;
        } else {
            end = a_end;
        }
        if b_end < end {
            end = b_end;
        }
    } else {
        // b is entirely before a.
        if a0 >= b_end {
            return None;
        }
        if b_end < high {
            end = high;
            high = b_end;
        } else {
            end = b_end;
        }
        if a_end < end {
            end = a_end;
        }
    }

    Some([high, end])
}
