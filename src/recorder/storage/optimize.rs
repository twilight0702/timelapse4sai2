//! Repack a stopped session without modifying it. Publish the manifest last.
use super::*;

pub fn optimize(
    source: &Path,
    destination: &Path,
    config: &Config,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Result<(u64, u64), String> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err("已取消优化".to_owned())
        } else {
            Ok(())
        }
    };
    let mut original = Session::open_with_check(source, check)?;
    let before = disk_bytes(source)?;
    let total = original.index.len();
    let version = if config.adaptive_xor { 2 } else { 1 };
    fs::create_dir(destination).map_err(err)?;
    let result = (|| {
        let mut blobs = open(&destination.join("blobs.bin"))?;
        let mut timeline = open(&destination.join("timeline.bin"))?;
        let mut index = codec::Index::new();
        let mut encoder = codec::Encoder::default();
        let mut previous = HashMap::new();
        let mut frames = 0;
        while let Some(batch) = original.next_batch()? {
            check()?;
            for event in &batch {
                let tiles = match event {
                    Event::Frame { changed_tiles, .. } => changed_tiles,
                    Event::Checkpoint { tiles, .. } => tiles,
                    Event::CanvasResize { .. } | Event::Transform { .. } => {
                        previous.clear();
                        encoder.clear();
                        continue;
                    }
                };
                for &(coord, id) in tiles {
                    if previous.insert(coord, id) == Some(id) {
                        continue;
                    }
                    check()?;
                    let raw = original.load_blob(id)?;
                    encoder.put(&mut blobs, &mut index, version, config, coord, (id, &raw))?;
                }
            }
            append(&mut timeline, &batch)?;
            frames += 1;
            progress(index.len(), total * 2);
        }
        if frames == 0 {
            return Err("没有可优化的画面".into());
        }
        drop(encoder);
        blobs.sync_all().map_err(err)?;
        timeline.sync_all().map_err(err)?;
        // Compare actual decoded bytes, not just compressed record checksums.
        for (i, &id) in index.keys().enumerate() {
            check()?;
            if codec::load(&mut blobs, &index, version, id)? != original.load_blob(id)? {
                return Err(format!("optimized tile mismatch {id:032x}"));
            }
            if i % 32 == 0 {
                progress(total + i, total * 2)
            }
        }
        check()?;
        original.stats.save(destination)?;
        File::create(destination.join("session.lock")).map_err(err)?;
        original.manifest.format_version = version;
        original.manifest.creation_time_unix_ms = timestamp();
        let temp = destination.join("manifest.tmp");
        let mut manifest = File::create(&temp).map_err(err)?;
        manifest
            .write_all(&serde_json::to_vec_pretty(&original.manifest).map_err(err)?)
            .map_err(err)?;
        manifest.sync_all().map_err(err)?;
        drop(manifest);
        let after = disk_bytes(destination)?;
        fs::rename(temp, destination.join("manifest.json")).map_err(err)?;
        Ok((before, after))
    })();
    if result.is_err() {
        // We created the directory exclusively. Never remove unrelated files.
        for name in [
            "manifest.tmp",
            "session.lock",
            "stats.tmp",
            "stats.json",
            "blobs.bin",
            "timeline.bin",
        ] {
            let _ = fs::remove_file(destination.join(name));
        }
        let _ = fs::remove_dir(destination);
    }
    result
}
