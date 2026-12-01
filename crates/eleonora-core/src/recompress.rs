//! Messages already stored rewritten to match Settings ▸ Data Files ▸ "Compress messages". The
//! switch decides how new mail is stored; this job brings what's stored already to the same form,
//! either way: uncompressed (each message's bytes readable in the message files with any tool) or
//! compressed again.
//!
//! As Optimize rewrites a pack (optimize.rs): every message still used in a pack that holds any
//! message in the other form is written again into the pack being written (re-encoded when it's
//! in the other form, copied as it is otherwise; checked against its checksum first), then the
//! database points at the new places in one transaction, then the old pack is deleted. Deleted
//! mail in those packs is left behind, so its space comes back too. A stop or a crash between
//! leaves the old pack in use and the new copies unused (Optimize removes them later): nothing is
//! ever lost or half-written. Uncompressing needs room: about as much again as the compressed
//! mail takes; the job measures first, and stops before a pack whose rewriting wouldn't fit
//! (keeping 2 GB free).

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::params;

use crate::error::{Error, Result};
use crate::library::{Access, Library};
use crate::optimize::POINTERS;
use crate::pack::Location;
use crate::progress::Progress;

/// What's kept free on the disk while rewriting (and the margin a plan asks for).
pub const KEEP_FREE: u64 = 2 * 1024 * 1024 * 1024;

/// What rewriting would do: the packs and messages in the other form, the room they take now,
/// about what they'll take after, and the disk's free space.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct RecompressPlan {
    /// The form wanted: compressed (true) or not (the setting).
    pub compress: bool,
    pub packs: usize,
    /// Messages in the other form (to be rewritten), and all messages in those packs.
    pub records: u64,
    pub records_in_packs: u64,
    pub bytes_now: u64,
    /// An estimate: uncompressed = each message's own size; compressed = about 55% of it.
    pub bytes_after: u64,
    pub free: Option<u64>,
    /// Whether the disk has room for it (always true when compressing).
    pub fits: bool,
}

/// What a run did.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct RecompressReport {
    pub compress: bool,
    pub packs_rewritten: u64,
    pub records_recoded: u64,
    pub records_copied: u64,
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// Why it stopped before the end (not enough room), when it did.
    pub stopped: Option<String>,
}

struct PackWork {
    pack: u32,
    size: u64,
    /// Each message still used: its place, whether it's in the other form, and its estimated new size.
    records: Vec<(Location, bool, u64)>,
}

impl Library {
    /// The places every message, copy, and attachment file has in the packs, by pack.
    fn used_places(&self) -> Result<BTreeMap<u32, Vec<Location>>> {
        let mut used: BTreeMap<u32, Vec<Location>> = BTreeMap::new();
        for table in POINTERS {
            let mut stmt = self.conn.prepare(&format!("SELECT DISTINCT pack, pack_offset, pack_len FROM \"{table}\""))?;
            for row in stmt.query_map([], |r| Ok(Location { pack: r.get::<_, i64>(0)? as u32, offset: r.get::<_, i64>(1)? as u64, len: r.get::<_, i64>(2)? as u32 }))? {
                let loc = row?;
                used.entry(loc.pack).or_default().push(loc);
            }
        }
        Ok(used)
    }

    /// The packs holding messages in the other form than the setting wants.
    fn recompress_work(&self, compress: bool, progress: &dyn Progress) -> Result<Vec<PackWork>> {
        let mut used = self.used_places()?;
        // (the pack being written too: the job itself starts a new one first, which holds nothing)
        let packs: Vec<u32> = self.packs.pack_ids()?;
        let mut work = Vec::new();
        for (n, pack) in packs.iter().enumerate() {
            if progress.canceled() {
                return Err(Error::Canceled);
            }
            if n % 10 == 0 {
                progress.report(n as u64, packs.len() as u64, &format!("Measuring the message files: {} of {}", n + 1, packs.len()));
            }
            let Some(places) = used.remove(pack) else { continue };
            let scan = self.packs.scan(*pack)?;
            let headers: HashMap<u64, crate::pack::RecordHeader> = scan.records.into_iter().map(|(l, h)| (l.offset, h)).collect();
            let mut seen = HashSet::new();
            let mut records = Vec::new();
            let mut any = false;
            for loc in places {
                if !seen.insert(loc.offset) {
                    continue;
                }
                let Some(h) = headers.get(&loc.offset) else { continue };
                let compressed = h.codec & !crate::pack::DETACHED != 0;
                let other = compressed != compress;
                let after = if !other {
                    loc.len as u64
                } else if compress {
                    // (compression's usual share on mail)
                    (h.raw_len as u64 * 55 / 100).min(loc.len as u64)
                } else {
                    (h.raw_len as u64 + h.meta_len as u64 + 64).max(loc.len as u64)
                };
                any |= other;
                records.push((loc, other, after));
            }
            if any {
                let size = std::fs::metadata(self.packs.pack_path(*pack)).map(|m| m.len()).unwrap_or(0);
                work.push(PackWork { pack: *pack, size, records });
            }
        }
        Ok(work)
    }

    /// What rewriting the stored messages to match "Compress messages" would do (nothing changed).
    pub fn recompress_plan(&self, progress: &dyn Progress) -> Result<RecompressPlan> {
        let compress = self.compresses_messages();
        let work = self.recompress_work(compress, progress)?;
        let bytes_now: u64 = work.iter().map(|w| w.size).sum();
        let bytes_after: u64 = work.iter().map(|w| w.records.iter().map(|r| r.2).sum::<u64>()).sum();
        let free = crate::phone_sync::free_space(&self.root);
        let fits = compress || free.is_none_or(|f| f >= bytes_after.saturating_sub(bytes_now) + KEEP_FREE);
        Ok(RecompressPlan {
            compress,
            packs: work.len(),
            records: work.iter().map(|w| w.records.iter().filter(|r| r.1).count() as u64).sum(),
            records_in_packs: work.iter().map(|w| w.records.len() as u64).sum(),
            bytes_now,
            bytes_after,
            free,
            fits,
        })
    }

    /// Rewrites the stored messages to match "Compress messages" (see the module's notes).
    pub fn recompress(&self, progress: &dyn Progress) -> Result<RecompressReport> {
        if self.access != Access::Write {
            return Err(Error::Other("open the library for writing to rewrite its messages".into()));
        }
        let compress = self.compresses_messages();
        let mut compression = self.compression();
        compression.store = !compress;
        let way = if compress { "compressed" } else { "uncompressed" };
        self.packs.rotate()?;
        let work = self.recompress_work(compress, progress)?;
        let mut report = RecompressReport { compress, ..Default::default() };
        if work.is_empty() {
            progress.report(1, 1, &format!("Every stored message is already {way}."));
            return Ok(report);
        }
        let total: u64 = work.iter().map(|w| w.records.len() as u64).sum();
        // (finding each row by its place: an index for this job only, as Optimize does)
        for table in POINTERS {
            self.conn.execute_batch(&format!("CREATE INDEX IF NOT EXISTS \"optimize_{table}\" ON \"{table}\" (pack, pack_offset)"))?;
        }
        let result = self.recompress_packs(&work, &compression, total, way, progress, &mut report);
        for table in POINTERS {
            self.conn.execute_batch(&format!("DROP INDEX IF EXISTS \"optimize_{table}\""))?;
        }
        result?;
        progress.report(total, total, &format!("Stored messages rewritten {way}."));
        Ok(report)
    }

    fn recompress_packs(&self, work: &[PackWork], compression: &crate::pack::Compression, total: u64, way: &str, progress: &dyn Progress, report: &mut RecompressReport) -> Result<()> {
        let mut done = 0u64;
        for (n, w) in work.iter().enumerate() {
            // room for this pack's new copies, with KEEP_FREE to spare (the old pack goes after)
            let after: u64 = w.records.iter().map(|r| r.2).sum();
            if let Some(free) = crate::phone_sync::free_space(&self.root)
                && free < after + KEEP_FREE
            {
                report.stopped = Some(format!(
                    "stopped before message file {} of {}: it needs about {:.1} GB and the disk has {:.1} GB free (2 GB is kept free). The rest stay as they are; free some space and run it again to carry on.",
                    n + 1,
                    work.len(),
                    after as f64 / 1e9,
                    free as f64 / 1e9
                ));
                return Ok(());
            }
            let mut moved: HashMap<u64, Location> = HashMap::new();
            for (loc, other, _) in &w.records {
                if progress.canceled() {
                    return Err(Error::Canceled);
                }
                let new = if *other {
                    report.records_recoded += 1;
                    self.packs.recode_record(*loc, compression)?
                } else {
                    report.records_copied += 1;
                    self.packs.copy_record(*loc)?
                };
                moved.insert(loc.offset, new);
                done += 1;
                if done % 200 == 0 {
                    progress.report(done, total, &format!("Rewriting stored messages {way}: message file {} of {}, message {} of {}", n + 1, work.len(), done, total));
                }
            }
            // the copies on the disk first, then the database points at them, then the old pack goes
            self.packs.flush(true)?;
            self.in_transaction(|| {
                for (old, new) in &moved {
                    for table in POINTERS {
                        self.conn.execute(
                            &format!("UPDATE \"{table}\" SET pack = ?3, pack_offset = ?4, pack_len = ?5 WHERE pack = ?1 AND pack_offset = ?2"),
                            params![w.pack as i64, *old as i64, new.pack as i64, new.offset as i64, new.len as i64],
                        )?;
                    }
                }
                Ok(())
            })?;
            let still: i64 = POINTERS
                .iter()
                .map(|t| self.conn.query_row(&format!("SELECT COUNT(*) FROM \"{t}\" WHERE pack = ?1"), params![w.pack as i64], |r| r.get::<_, i64>(0)))
                .sum::<rusqlite::Result<i64>>()?;
            if still > 0 {
                return Err(Error::Other(format!("message file {} is still used by {still} rows after rewriting it: left as it is", w.pack)));
            }
            self.packs.remove_pack(w.pack)?;
            report.packs_rewritten += 1;
            report.bytes_before += w.size;
            report.bytes_after += moved.values().map(|l| l.len as u64).sum::<u64>();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::library::{Access, COMPRESS_SETTING, Library};
    use crate::progress::Silent;

    #[test]
    fn stored_messages_are_rewritten_uncompressed_and_back_reading_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib");
        let messages: Vec<Vec<u8>> = (0..40)
            .map(|i| format!("From: a{i}@example.com\r\nSubject: Message {i}\r\nMessage-ID: <{i}@x>\r\n\r\n{}\r\n", "Some words that compress well. ".repeat(40)).into_bytes())
            .collect();
        let mut l = Library::open(&path, Access::Write, &Silent).unwrap();
        let mut files = Vec::new();
        for (n, m) in messages.iter().enumerate() {
            let file = dir.path().join(format!("{n}.eml"));
            std::fs::write(&file, m).unwrap();
            files.push(file);
        }
        crate::import(&mut l, &files, &crate::ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let ids: Vec<i64> = l.conn.prepare("SELECT id FROM messages ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(ids.len(), 40);
        let read_all = |l: &Library| ids.iter().map(|id| l.raw_message(*id).unwrap()).collect::<Vec<_>>();
        assert_eq!(read_all(&l), messages);
        let compressed_size = l.packs.disk_size().unwrap();
        // compressed already: nothing to do
        let plan = l.recompress_plan(&Silent).unwrap();
        assert!(plan.compress && plan.packs == 0 && plan.records == 0);
        // uncompressed: every message rewritten, read the same, the files bigger, the words in them
        l.set_setting(COMPRESS_SETTING, "off").unwrap();
        let plan = l.recompress_plan(&Silent).unwrap();
        assert!(!plan.compress && plan.records == 40 && plan.bytes_after > plan.bytes_now, "{plan:?}");
        let r = l.recompress(&Silent).unwrap();
        assert_eq!((r.records_recoded, r.stopped.is_none()), (40, true), "{r:?}");
        assert_eq!(read_all(&l), messages);
        assert!(l.packs.disk_size().unwrap() > compressed_size);
        let mut on_disk = Vec::new();
        for p in l.packs.pack_ids().unwrap() {
            on_disk.extend(std::fs::read(l.packs.pack_path(p)).unwrap());
        }
        assert!(on_disk.windows(b"Subject: Message 7\r\n".len()).any(|w| w == b"Subject: Message 7\r\n"));
        assert_eq!(l.recompress_plan(&Silent).unwrap().records, 0, "nothing left in the other form");
        // and compressed again
        l.set_setting(COMPRESS_SETTING, "on").unwrap();
        let r = l.recompress(&Silent).unwrap();
        assert_eq!(r.records_recoded, 40);
        assert_eq!(read_all(&l), messages);
        assert!(l.packs.disk_size().unwrap() < compressed_size * 2);
    }
}
