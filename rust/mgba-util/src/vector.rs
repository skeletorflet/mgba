//! Vector macros, ported from `src/util/vector.h`.
//!
//! The C `DECLARE_VECTOR`/`DEFINE_VECTOR` macros produce a struct with a pointer, size and
//! capacity plus operations. This is the Rust equivalent over `Vec<T>`, keeping the C
//! operations that consumers actually use (`Append`, `Resize`, `Shift`, `Unshift`, `Copy`,
//! `Clear`, `EnsureCapacity`).

pub struct Vector<T> {
    items: Vec<T>,
}

impl<T> Default for Vector<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Vector<T> {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            items: Vec::with_capacity(capacity.max(4)),
        }
    }
}

impl<T: Clone + Default> Vector<T> {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn as_slice(&self) -> &[T] {
        &self.items
    }

    pub fn get(&self, location: usize) -> Option<&T> {
        self.items.get(location)
    }

    pub fn get_mut(&mut self, location: usize) -> Option<&mut T> {
        self.items.get_mut(location)
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn append(&mut self, value: T) {
        self.items.push(value);
    }

    pub fn ensure_capacity(&mut self, capacity: usize) {
        if capacity > self.items.len() {
            self.items.reserve(capacity - self.items.len());
        }
    }

    /// Changes the size, filling new slots with `T::default`; false if shrinking past zero.
    pub fn resize(&mut self, change: isize) -> bool {
        if change > 0 {
            self.items
                .extend(std::iter::repeat_with(T::default).take(change as usize));
            true
        } else {
            let remove = change.unsigned_abs();
            if remove > self.items.len() {
                return false;
            }
            self.items.truncate(self.items.len() - remove);
            true
        }
    }

    /// Removes `difference` slots at `location`, like the C `Shift`.
    pub fn shift(&mut self, location: usize, difference: usize) -> bool {
        let len = self.items.len();
        if location >= len || location + difference > len {
            return false;
        }
        self.items.drain(location..location + difference);
        true
    }

    /// Inserts `difference` slots at `location`, like the C `Unshift` (which duplicates the
    /// tail into the inserted slots).
    pub fn unshift(&mut self, location: usize, difference: usize) -> bool {
        let len = self.items.len();
        if location >= len || location + difference > len {
            return false;
        }
        if difference == 0 {
            return true;
        }
        let tail = self.items[location..].to_vec();
        let inserted = tail[..difference].to_vec();
        self.items.truncate(location);
        self.items.extend_from_slice(&inserted);
        self.items.extend_from_slice(&tail);
        true
    }

    /// Replaces the contents with a copy of `source`, like the C `Copy`.
    pub fn copy_from(&mut self, source: &Self) {
        self.items.clear();
        self.items.extend_from_slice(&source.items);
    }
}

#[cfg(test)]
mod tests {
    use super::Vector;

    #[test]
    fn shift_and_unshift_match_the_macros() {
        let mut vector = Vector::<i32>::with_capacity(8);
        for value in [1, 2, 3, 4] {
            vector.append(value);
        }
        assert!(vector.shift(1, 2));
        assert_eq!(vector.as_slice(), &[1, 4]);

        let mut vector = Vector::<i32>::with_capacity(8);
        for value in [1, 2, 3] {
            vector.append(value);
        }
        assert!(vector.unshift(1, 2));
        assert_eq!(vector.as_slice(), &[1, 2, 3, 2, 3]);
    }

    #[test]
    fn resize_and_copy() {
        let mut vector = Vector::<i32>::with_capacity(8);
        assert!(vector.resize(3));
        assert_eq!(vector.as_slice(), &[0, 0, 0]);
        assert!(vector.resize(-2));
        assert_eq!(vector.as_slice(), &[0]);
        assert!(!vector.resize(-2));

        let mut copy = Vector::<i32>::new();
        copy.copy_from(&vector);
        assert_eq!(copy.as_slice(), vector.as_slice());
    }
}
