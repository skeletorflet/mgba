//! Rectangle helpers from `src/util/geometry.c` that the image compositor and painter use.

/// A rectangle in image coordinates, matching `struct mRectangle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rectangle {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// A width/height pair, matching `struct mSize`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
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
}

/// Intersects `dst` with `add` in place, mirroring `mRectangleIntersection`.
///
/// The C function is not a plain `min/max`: it returns the two unconditionally-ordered edge values
/// as the middle edge, so a rectangle fully containing the other yields the inner one. This port
/// keeps that arithmetic, including its behavior for negative sizes.
pub fn intersection(dst: &mut Rectangle, add: &Rectangle) -> bool {
    let Some((x1, x2)) = sort_axis(dst.x, dst.width, add.x, add.width) else {
        return false;
    };
    let Some((y1, y2)) = sort_axis(dst.y, dst.height, add.y, add.height) else {
        return false;
    };
    dst.x = x1;
    dst.width = x2 - x1;
    dst.y = y1;
    dst.height = y2 - y1;
    true
}

fn sort_axis(dst_z: i32, dst_m: i32, add_z: i32, add_m: i32) -> Option<(i32, i32)> {
    let dst_end = dst_z + dst_m;
    let add_end = add_z + add_m;

    let mut z1 = if dst_z < add_z { add_z } else { dst_z };

    let z2;
    if dst_end < add_end {
        if dst_end <= add_z {
            return None;
        }
        if dst_end < z1 {
            z2 = z1;
            z1 = dst_end;
        } else {
            z2 = dst_end;
        }
    } else {
        if dst_z >= add_end {
            return None;
        }
        if add_end < z1 {
            z2 = z1;
            z1 = add_end;
        } else {
            z2 = add_end;
        }
    }

    let mut z2 = z2;
    let far = if dst_end < add_end { add_end } else { dst_end };
    if far < z2 {
        z2 = far;
    }
    Some((z1, z2))
}
