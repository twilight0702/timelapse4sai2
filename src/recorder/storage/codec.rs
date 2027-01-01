use super::*;
use std::collections::VecDeque;

pub(super) const MAX_DEPTH: u8 = 16;
#[derive(Clone, Copy)]
pub(super) struct Location {
    pub offset: u64,
    pub depth: u8,
}
pub(super) type Index = HashMap<BlobId, Location>;

// The outer record and the identity of the decoded tile are unchanged.
fn payload(version: u32, bytes: &[u8]) -> Result<(Option<BlobId>, &[u8]), String> {
    if version == 1 {
        return Ok((None, bytes));
    }
    match bytes {
        [0, rest @ ..] => Ok((None, rest)),
        [1, rest @ ..] if rest.len() > 16 => Ok((
            Some(u128::from_le_bytes(rest[..16].try_into().unwrap())),
            &rest[16..],
        )),
        _ => Err("invalid v2 tile encoding".into()),
    }
}

pub(super) fn register(
    index: &mut Index,
    version: u32,
    blob: &Blob,
    offset: u64,
) -> Result<(), String> {
    let (base, _) = payload(version, &blob.compressed)?;
    let depth = match base {
        None => 0,
        Some(id) => {
            index
                .get(&id)
                .ok_or("missing or forward delta reference")?
                .depth
                + 1
        }
    };
    if depth > MAX_DEPTH {
        return Err("delta chain too deep".into());
    }
    if index.insert(blob.id, Location { offset, depth }).is_some() {
        return Err("duplicate blob identity".into());
    }
    Ok(())
}

fn xor_in_place(raw: &mut [u8], prior: &[u8]) {
    for (a, b) in raw.iter_mut().zip(prior) {
        *a ^= b;
    }
}

pub(super) fn load(
    file: &mut File,
    index: &Index,
    version: u32,
    id: BlobId,
) -> Result<Vec<u8>, String> {
    let loc = index
        .get(&id)
        .ok_or_else(|| format!("missing referenced blob {id:032x}"))?;
    file.seek(SeekFrom::Start(loc.offset)).map_err(err)?;
    let data = next(file)?.ok_or("incomplete blob record")?;
    let blob: Blob = bincode::deserialize(&data).map_err(err)?;
    if blob.id != id {
        return Err("blob index mismatch".into());
    }
    decode(file, index, version, blob)
}

pub(super) fn decode(
    file: &mut File,
    index: &Index,
    version: u32,
    blob: Blob,
) -> Result<Vec<u8>, String> {
    let (base, data) = payload(version, &blob.compressed)?;
    if data.len() > TILE_BYTES * 2 {
        return Err("oversized compressed tile".into());
    }
    let mut raw = zstd::bulk::decompress(data, TILE_BYTES)
        .map_err(|e| format!("corrupt blob {:032x}: {e}", blob.id))?;
    if let Some(id) = base {
        // Even if the file changes after indexing, recursion must strictly decrease.
        let here = index.get(&blob.id).ok_or("unindexed delta")?;
        let prior = index.get(&id).ok_or("missing delta base")?;
        if prior.offset >= here.offset || prior.depth + 1 != here.depth {
            return Err("invalid delta dependency".into());
        }
        drop(blob.compressed);
        let previous = load(file, index, version, id)?;
        xor_in_place(&mut raw, &previous);
    }
    verify_identity(blob.id, &raw)?;
    Ok(raw)
}

struct Cached {
    coord: Coord,
    id: BlobId,
    raw: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Encoder {
    recent: VecDeque<Cached>,
}
impl Encoder {
    pub fn clear(&mut self) {
        self.recent.clear()
    }
    // LRU entries are keyed by canvas coordinate, including repeated and undone tiles.
    pub fn put(
        &mut self,
        file: &mut File,
        index: &mut Index,
        version: u32,
        config: &Config,
        coord: Coord,
        blob: (BlobId, &[u8]),
    ) -> Result<Option<usize>, String> {
        let (id, raw) = blob;
        let slots = if version == 2 && config.adaptive_xor {
            config.cache_size_mb.min(256) as usize * 4
        } else {
            0
        };
        let mut previous = self
            .recent
            .iter()
            .position(|v| v.coord == coord)
            .and_then(|i| self.recent.remove(i));
        let written = if index.contains_key(&id) {
            None
        } else {
            let mut full = zstd::bulk::compress(raw, config.zstd_level).map_err(err)?;
            if version == 2 {
                full.insert(0, 0);
                if let Some(prior) = previous
                    .as_mut()
                    .filter(|v| index[&v.id].depth < config.max_delta_depth.min(MAX_DEPTH))
                {
                    // The old coordinate has been evicted. Reuse its buffer as scratch.
                    xor_in_place(&mut prior.raw, raw);
                    let delta = zstd::bulk::compress(&prior.raw, config.zstd_level).map_err(err)?;
                    if delta.len() + 17 < full.len() {
                        full.clear();
                        full.push(1);
                        full.extend_from_slice(&prior.id.to_le_bytes());
                        full.extend_from_slice(&delta);
                    }
                }
            }
            let blob = Blob {
                id,
                compressed: full,
            };
            let offset = file.stream_position().map_err(err)?;
            append(file, &blob)?;
            register(index, version, &blob, offset)?;
            Some(blob.compressed.len())
        };
        if slots > 0 {
            let reuse = previous.or_else(|| {
                if self.recent.len() >= slots {
                    self.recent.pop_front()
                } else {
                    None
                }
            });
            let mut buf = reuse.map(|v| v.raw).unwrap_or_default();
            buf.clear();
            buf.extend_from_slice(raw);
            self.recent.push_back(Cached {
                coord,
                id,
                raw: buf,
            });
        }
        Ok(written)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_tags_missing_bases_and_unbounded_chains() {
        let mut index = Index::new();
        let mut b = Blob {
            id: 0,
            compressed: vec![2, 1],
        };
        assert!(register(&mut index, 2, &b, 0).is_err());
        b.compressed = vec![1; 18];
        assert!(register(&mut index, 2, &b, 0).is_err());
        b.compressed = vec![0, 1];
        register(&mut index, 2, &b, 0).unwrap();
        for i in 1..=MAX_DEPTH as u128 + 1 {
            let mut compressed = vec![1];
            compressed.extend_from_slice(&(i - 1).to_le_bytes());
            compressed.push(42);
            let result = register(&mut index, 2, &Blob { id: i, compressed }, i as u64);
            assert_eq!(result.is_ok(), i <= MAX_DEPTH as u128);
        }
    }
    #[test]
    fn limits_depth_evicts_cold_tiles_and_falls_back_when_full_is_smaller() {
        let path =
            std::env::temp_dir().join(format!("xor-cache-{}-{}", std::process::id(), timestamp()));
        let mut file = File::create_new(&path).unwrap();
        let mut encoder = Encoder::default();
        let mut index = Index::new();
        let cfg = Config {
            cache_size_mb: 1,
            max_delta_depth: 2,
            ..Default::default()
        };
        let mut originals = vec![];
        let mut raw = (0..TILE_BYTES).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        for (n, want) in [0, 1, 2, 0].into_iter().enumerate() {
            raw[100 + n] = 255;
            let id = xxh3_128(&raw);
            encoder
                .put(&mut file, &mut index, 2, &cfg, (0, 0), (id, &raw))
                .unwrap();
            assert_eq!(index[&id].depth, want);
            originals.push((id, raw.clone()));
        }
        for x in 1..=4 {
            let (id, v) = &originals[0];
            assert!(
                encoder
                    .put(&mut file, &mut index, 2, &cfg, (x, 0), (*id, v))
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(encoder.recent.len(), 4);
        assert!(encoder.recent.iter().all(|c| c.coord.0 != 0));
        let zeros = vec![0; TILE_BYTES];
        let id = xxh3_128(&zeros);
        encoder
            .put(&mut file, &mut index, 2, &cfg, (4, 0), (id, &zeros))
            .unwrap();
        assert_eq!(index[&id].depth, 0);
        for (id, expected) in originals {
            assert_eq!(load(&mut file, &index, 2, id).unwrap(), expected);
        }
        drop(file);
        fs::remove_file(path).unwrap();
    }
}
