//! `Table` and `HashTable`, ported from `src/util/table.c`.
//!
//! The C implementation keeps a power-of-two array of bucket lists. Inserts append to the
//! bucket list, removals swap the last entry into the hole, and the table expands by 4x when
//! `size >= tableSize * 4`. Iteration walks buckets and their entries in that order, which is
//! observable in callers, so this port keeps the same layout and growth rules.
//!
//! Values are owned in Rust (the C table stores `void*` and a deinitializer); keys of a
//! `HashTable` are owned byte strings. String and binary hashing are the same for NUL-free
//! keys, which is how mGBA uses them.

fn hash32(key: &[u8], seed: u32) -> u32 {
    let mut hash = seed;
    let (blocks, tail) = key.as_chunks::<4>();
    for block in blocks {
        let mut value = u32::from_le_bytes(*block);
        value = value
            .wrapping_mul(0xcc9e_2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b87_3593);
        hash ^= value;
        hash = hash
            .rotate_left(13)
            .wrapping_mul(5)
            .wrapping_add(0xe654_6b64);
    }
    if !tail.is_empty() {
        let mut value = tail[0] as u32;
        if tail.len() > 1 {
            value ^= (tail[1] as u32) << 8;
        }
        if tail.len() > 2 {
            value ^= (tail[2] as u32) << 16;
        }
        value = value
            .wrapping_mul(0xcc9e_2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b87_3593);
        hash ^= value;
    }
    hash ^= key.len() as u32;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85eb_ca6b);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xc2b2_ae35);
    hash ^ (hash >> 16)
}

type Bucket<V> = Vec<(u32, V)>;
type HashBucket<V> = Vec<(u32, Box<[u8]>, V)>;

const INITIAL_SIZE: usize = 8;
const REBALANCE_THRESHOLD: usize = 4;

fn normalize_size(size: usize) -> usize {
    if size < 2 {
        INITIAL_SIZE
    } else if size.is_power_of_two() {
        size
    } else {
        size.next_power_of_two()
    }
}

/// Table keyed by `u32`, like the C `Table` pair of `TableInit`/`TableInsert`.
pub struct Table<V> {
    buckets: Vec<Bucket<V>>,
    size: usize,
}

impl<V> Table<V> {
    pub fn new(initial_size: usize) -> Self {
        let size = normalize_size(initial_size);
        Self {
            buckets: (0..size).map(|_| Vec::new()).collect(),
            size: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    pub fn clear(&mut self) {
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        self.size = 0;
    }

    fn bucket(&self, key: u32) -> usize {
        key as usize & (self.buckets.len() - 1)
    }

    pub fn get(&self, key: u32) -> Option<&V> {
        let bucket = &self.buckets[self.bucket(key)];
        bucket
            .iter()
            .find_map(|(stored, value)| (*stored == key).then_some(value))
    }

    pub fn insert(&mut self, key: u32, value: V) {
        if self.size >= self.buckets.len() * REBALANCE_THRESHOLD {
            self.rebuild();
        }
        let bucket = self.bucket(key);
        if let Some((_, stored)) = self.buckets[bucket]
            .iter_mut()
            .find(|(stored, _)| *stored == key)
        {
            *stored = value;
            return;
        }
        self.buckets[bucket].push((key, value));
        self.size += 1;
    }

    pub fn remove(&mut self, key: u32) {
        let bucket = self.bucket(key);
        if let Some(index) = self.buckets[bucket]
            .iter()
            .position(|(stored, _)| *stored == key)
        {
            self.buckets[bucket].swap_remove(index);
            self.size -= 1;
        }
    }

    fn rebuild(&mut self) {
        let old = std::mem::take(&mut self.buckets);
        let new_size = old.len() * REBALANCE_THRESHOLD;
        self.buckets = (0..new_size).map(|_| Vec::new()).collect();
        for bucket in old {
            for (key, value) in bucket {
                let index = key as usize & (new_size - 1);
                self.buckets[index].push((key, value));
            }
        }
    }

    /// Entries in bucket order, then insertion order within the bucket.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &V)> {
        self.buckets
            .iter()
            .flat_map(|bucket| bucket.iter().map(|(key, value)| (*key, value)))
    }
}

/// Hash table keyed by bytes, like the C `HashTable`.
pub struct HashTable<V> {
    buckets: Vec<HashBucket<V>>,
    size: usize,
    seed: u32,
}

impl<V> HashTable<V> {
    pub fn new(initial_size: usize) -> Self {
        let size = normalize_size(initial_size);
        Self {
            buckets: (0..size).map(|_| Vec::new()).collect(),
            size: 0,
            seed: 1,
        }
    }

    pub fn len(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    pub fn clear(&mut self) {
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        self.size = 0;
    }

    fn bucket(&self, hash: u32) -> usize {
        hash as usize & (self.buckets.len() - 1)
    }

    pub fn get(&self, key: &[u8]) -> Option<&V> {
        let hash = hash32(key, self.seed);
        self.buckets[self.bucket(hash)]
            .iter()
            .find_map(|(stored_hash, stored_key, value)| {
                (*stored_hash == hash && stored_key.as_ref() == key).then_some(value)
            })
    }

    pub fn get_mut(&mut self, key: &[u8]) -> Option<&mut V> {
        let hash = hash32(key, self.seed);
        let bucket = self.bucket(hash);
        self.buckets[bucket]
            .iter_mut()
            .find_map(|(stored_hash, stored_key, value)| {
                (*stored_hash == hash && stored_key.as_ref() == key).then_some(value)
            })
    }

    pub fn insert(&mut self, key: &[u8], value: V) {
        let mut hash = hash32(key, self.seed);
        if self.size >= self.buckets.len() * REBALANCE_THRESHOLD {
            self.rebuild();
            hash = hash32(key, self.seed);
        }
        let bucket = self.bucket(hash);
        if let Some((_, _, stored)) = self.buckets[bucket]
            .iter_mut()
            .find(|(stored_hash, stored_key, _)| *stored_hash == hash && stored_key.as_ref() == key)
        {
            *stored = value;
            return;
        }
        self.buckets[bucket].push((hash, key.into(), value));
        self.size += 1;
    }

    pub fn remove(&mut self, key: &[u8]) {
        let hash = hash32(key, self.seed);
        let bucket = self.bucket(hash);
        if let Some(index) = self.buckets[bucket]
            .iter()
            .position(|(stored_hash, stored_key, _)| {
                *stored_hash == hash && stored_key.as_ref() == key
            })
        {
            self.buckets[bucket].swap_remove(index);
            self.size -= 1;
        }
    }

    fn rebuild(&mut self) {
        let old = std::mem::take(&mut self.buckets);
        let new_size = old.len() * REBALANCE_THRESHOLD;
        self.seed = self.seed.wrapping_mul(134_775_813).wrapping_add(1);
        self.buckets = (0..new_size).map(|_| Vec::new()).collect();
        for bucket in old {
            for (_, key, value) in bucket {
                let hash = hash32(&key, self.seed);
                let index = self.bucket(hash);
                self.buckets[index].push((hash, key, value));
            }
        }
    }

    /// Entries in bucket order, then insertion order within the bucket.
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &V)> {
        self.buckets
            .iter()
            .flat_map(|bucket| bucket.iter().map(|(_, key, value)| (key.as_ref(), value)))
    }
}
