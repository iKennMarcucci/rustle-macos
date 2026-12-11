use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use super::Spec;
use super::codec::{Reader, Writer, put_varint};

const MAGIC: &[u8; 5] = b"RSPC\x02";

pub type Decompress = fn(&[u8], usize) -> Option<Vec<u8>>;

#[derive(Debug, Clone)]
struct Chunk {
    offset: usize,
    stored: usize,
    raw: usize,
    description: Option<String>,
}

pub struct SpecPack {
    data: Cow<'static, [u8]>,
    names: Vec<(String, usize)>,
    chunks: Vec<Chunk>,
    decompress: Decompress,
    cache: Mutex<HashMap<usize, Option<Arc<Spec>>>>,
}

/// Builds a spec pack: one compressed chunk per command behind a sorted name index with root descriptions.
///
/// # Arguments
/// * `entries` - Each spec with the key it is loaded by (a command name or a `loadSpec` path).
/// * `compress` - Returns smaller bytes, or `None` to store a chunk as it is.
///
/// # Returns
/// The pack; root names that no key claims are indexed too.
pub fn encode(entries: &[(String, Spec)], compress: impl Fn(&[u8]) -> Option<Vec<u8>>) -> Vec<u8> {
    let mut names = BTreeMap::new();
    for (chunk, (key, _)) in entries.iter().enumerate() {
        names.insert(key.clone(), chunk);
    }
    for (chunk, (_, spec)) in entries.iter().enumerate() {
        for name in &spec.names {
            names.entry(name.clone()).or_insert(chunk);
        }
    }
    let mut out = MAGIC.to_vec();
    put_varint(&mut out, names.len() as u64);
    for (name, chunk) in &names {
        put_varint(&mut out, name.len() as u64);
        out.extend_from_slice(name.as_bytes());
        put_varint(&mut out, *chunk as u64);
    }
    let mut data = Vec::new();
    put_varint(&mut out, entries.len() as u64);
    for (_, spec) in entries {
        let raw = Writer::chunk(spec);
        let stored = compress(&raw)
            .filter(|packed| packed.len() < raw.len())
            .unwrap_or_else(|| raw.clone());
        put_varint(&mut out, stored.len() as u64);
        put_varint(&mut out, raw.len() as u64);
        let description = spec.description.as_deref().unwrap_or_default();
        put_varint(&mut out, description.len() as u64);
        out.extend_from_slice(description.as_bytes());
        data.extend_from_slice(&stored);
    }
    out.extend_from_slice(&data);
    out
}

impl SpecPack {
    /// Reads a pack's index; commands are decoded on first use.
    ///
    /// # Arguments
    /// * `data` - The pack, usually embedded in the binary.
    /// * `decompress` - Restores a compressed chunk of a known size.
    ///
    /// # Returns
    /// The pack, or `None` when the index is damaged.
    pub fn open(data: impl Into<Cow<'static, [u8]>>, decompress: Decompress) -> Option<Self> {
        let data = data.into();
        let mut reader = Reader::new(&data);
        if reader.take(MAGIC.len())? != MAGIC {
            return None;
        }
        let count = reader.count()?;
        let mut names = Vec::with_capacity(count);
        for _ in 0..count {
            let len = reader.count()?;
            let name = std::str::from_utf8(reader.take(len)?).ok()?.to_string();
            let chunk = usize::try_from(reader.varint()?).ok()?;
            names.push((name, chunk));
        }
        let count = reader.count()?;
        let mut sizes = Vec::with_capacity(count);
        for _ in 0..count {
            let stored = usize::try_from(reader.varint()?).ok()?;
            let raw = usize::try_from(reader.varint()?).ok()?;
            let len = reader.count()?;
            let description = std::str::from_utf8(reader.take(len)?).ok()?;
            sizes.push((
                stored,
                raw,
                (!description.is_empty()).then(|| description.to_string()),
            ));
        }
        let mut offset = reader.position();
        let mut chunks = Vec::with_capacity(count);
        for (stored, raw, description) in sizes {
            chunks.push(Chunk {
                offset,
                stored,
                raw,
                description,
            });
            offset = offset.checked_add(stored)?;
        }
        let sorted = names.windows(2).all(|pair| pair[0].0 < pair[1].0);
        let linked = names.iter().all(|(_, chunk)| *chunk < chunks.len());
        (offset == data.len() && sorted && linked).then(|| Self {
            data,
            names,
            chunks,
            decompress,
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// Returns every indexed name in order.
    ///
    /// # Returns
    /// Command names and `loadSpec` paths.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|(name, _)| name.as_str())
    }

    /// Tells whether a name has a spec without decoding it.
    ///
    /// # Arguments
    /// * `name` - A command name or `loadSpec` path.
    ///
    /// # Returns
    /// True when the index holds it.
    pub fn contains(&self, name: &str) -> bool {
        self.chunk_of(name).is_some()
    }

    /// Returns a command's root description without decoding its spec.
    ///
    /// # Arguments
    /// * `name` - A command name or `loadSpec` path.
    ///
    /// # Returns
    /// The description, or `None`.
    pub fn describe(&self, name: &str) -> Option<&str> {
        self.chunks
            .get(self.chunk_of(name)?)?
            .description
            .as_deref()
    }

    /// Returns a command's spec, decoding it the first time.
    ///
    /// # Arguments
    /// * `name` - A command name or `loadSpec` path.
    ///
    /// # Returns
    /// The spec, or `None` when unknown or damaged.
    pub fn get(&self, name: &str) -> Option<Arc<Spec>> {
        let chunk = self.chunk_of(name)?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache
            .entry(chunk)
            .or_insert_with(|| self.decode(chunk).map(Arc::new))
            .clone()
    }

    /// Finds the chunk that holds a name.
    ///
    /// # Arguments
    /// * `name` - The name.
    ///
    /// # Returns
    /// The chunk index, or `None`.
    fn chunk_of(&self, name: &str) -> Option<usize> {
        self.names
            .binary_search_by(|(key, _)| key.as_str().cmp(name))
            .ok()
            .map(|found| self.names[found].1)
    }

    /// Decompresses and decodes one chunk.
    ///
    /// # Arguments
    /// * `chunk` - The chunk index.
    ///
    /// # Returns
    /// The spec, or `None` when damaged.
    fn decode(&self, chunk: usize) -> Option<Spec> {
        let Chunk {
            offset,
            stored,
            raw,
            ..
        } = *self.chunks.get(chunk)?;
        let bytes = self.data.get(offset..offset.checked_add(stored)?)?;
        if stored == raw {
            return Reader::chunk(bytes);
        }
        let restored = (self.decompress)(bytes, raw)?;
        Reader::chunk(&restored)
    }
}
