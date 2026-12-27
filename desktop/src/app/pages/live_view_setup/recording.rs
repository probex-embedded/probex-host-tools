// SPDX-License-Identifier: BSD-3-Clause
//! The capture worker appends whole bursts to a temporary file. A snapshot
//! owns the file and an immutable prefix, even after a new capture starts.
use super::{capture::CapturePlan, Variable, ViewSample, SAMPLE_LIMIT};
use probex_runtime::watch::WatchBatch;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    sync::Arc,
};
use tempfile::NamedTempFile;

#[derive(Clone)]
pub(crate) struct Recording {
    file: Arc<NamedTempFile>,
    plan: Arc<CapturePlan>,
    window: Arc<AtomicU32>,
    last: u64,
    end: u64,
    pub(super) count: u64,
}

pub(crate) struct Update {
    pub(super) snapshot: Recording,
    pub(super) preview: Vec<ViewSample>,
}

impl Recording {
    pub(super) fn new(plan: CapturePlan) -> io::Result<Self> {
        Ok(Self {
            window: Arc::default(),
            file: Arc::new(NamedTempFile::new()?),
            plan: Arc::new(plan),
            last: 0,
            end: 0,
            count: 0,
        })
    }

    pub(super) fn set_window_ms(&self, ms: f64) {
        self.window.store(ms.ceil() as u32, Ordering::Relaxed);
    }
    pub(super) fn window_ms(&self, initial: f64) -> f64 {
        match self.window.load(Ordering::Relaxed) {
            0 => initial,
            n => f64::from(n),
        }
    }
    pub(super) fn append(&mut self, mark: f64, batch: &WatchBatch) -> io::Result<()> {
        let mut file = self.file.as_file();
        let count = batch.rows.len() / self.plan.stride();
        file.write_all(&mark.to_le_bytes())?;
        file.write_all(&batch.timer_hz.to_le_bytes())?;
        file.write_all(&(count as u32).to_le_bytes())?;
        file.write_all(&batch.rows)?;
        self.last = self.end;
        self.end += 16 + batch.rows.len() as u64;
        self.count += count as u64;
        Ok(())
    }

    pub(super) fn visit(
        &self,
        offset: u64,
        mut visit: impl FnMut(u64, f64, u32, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut file = self.file.reopen()?;
        file.seek(SeekFrom::Start(offset))?;
        let mut reader = BufReader::new(file);
        let mut position = offset;
        let mut burst = 0;
        let mut bytes = Vec::new();
        while position < self.end {
            let mut header = [0; 16];
            reader.read_exact(&mut header)?;
            let mark = f64::from_le_bytes(header[..8].try_into().unwrap());
            let timer = u32::from_le_bytes(header[8..12].try_into().unwrap());
            let count = u32::from_le_bytes(header[12..].try_into().unwrap());
            bytes.resize(count as usize * self.plan.stride(), 0);
            reader.read_exact(&mut bytes)?;
            for (time, row) in self.plan.timed(mark, timer, &bytes) {
                visit(burst, time, timer, row)?;
            }
            position += 16 + bytes.len() as u64;
            burst += 1;
        }
        Ok(())
    }

    // Single-shot edge detection must see all rows, including edges inside
    // the same display bucket.
    pub(super) fn trigger_rows(&self, mut emit: impl FnMut(ViewSample) -> bool) -> io::Result<()> {
        let mut done = false;
        self.visit(self.last, |_, time, _, row| {
            if !done {
                done = emit(self.plan.sample(time, &row[12..]));
            }
            Ok(())
        })
    }

    pub(super) fn csv(&self, variables: &[Variable], file: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(file);
        write!(out, "time_ms")?;
        for variable in variables {
            write!(out, ",\"{}\"", variable.name.replace('"', "\"\""))?;
        }
        writeln!(out, ",burst,index,cycles,timer_hz,raw_le_hex")?;
        self.visit(0, |burst, time, timer, row| {
            write!(out, "{time:.6}")?;
            for (loc, offset) in &self.plan.decoders {
                write!(out, ",")?;
                if let Some(value) = loc.decode(&row[12 + offset..]).filter(|v| v.is_finite()) {
                    write!(out, "{value}")?;
                }
            }
            let index = u32::from_le_bytes(row[..4].try_into().unwrap());
            let cycles = u64::from_le_bytes(row[4..12].try_into().unwrap());
            write!(out, ",{burst},{index},{cycles},{timer},0x")?;
            for byte in &row[12..] {
                write!(out, "{byte:02x}")?;
            }
            writeln!(out)
        })?;
        out.flush()
    }

    pub(super) fn preview(&self, mark: f64, batch: &WatchBatch, hz: u32, window_ms: f64) -> Update {
        // Keep the first/last row and each lane's extrema in time order.
        // Reserve slack for partial buckets at the ends of finite bursts.
        let stride = self.plan.stride();
        let points = 2 + 2 * self.plan.decoders.len();
        let desired = (window_ms * f64::from(hz) / 1000.).ceil() as usize;
        let bucket = if desired <= SAMPLE_LIMIT {
            1
        } else {
            (desired * points).div_ceil(SAMPLE_LIMIT * 3 / 4)
        };
        let mut preview = Vec::new();
        let mut selected = Vec::with_capacity(points);
        let mut times = self.plan.timed(mark, batch.timer_hz, &batch.rows);
        for group in batch.rows.chunks(bucket * stride) {
            let n = group.len() / stride;
            selected.clear();
            if n > points {
                selected.extend([0, n - 1]);
                for (loc, offset) in &self.plan.decoders {
                    let mut min = (f64::INFINITY, 0);
                    let mut max = (f64::NEG_INFINITY, 0);
                    for (i, row) in group.chunks_exact(stride).enumerate() {
                        if let Some(v) = loc.decode(&row[12 + offset..]).filter(|v| v.is_finite()) {
                            if v < min.0 {
                                min = (v, i);
                            }
                            if v > max.0 {
                                max = (v, i);
                            }
                        }
                    }
                    selected.extend([min.1, max.1]);
                }
                selected.sort_unstable();
                selected.dedup();
            }
            for (i, (time, row)) in times.by_ref().take(n).enumerate() {
                if n <= points || selected.binary_search(&i).is_ok() {
                    preview.push(self.plan.sample(time, &row[12..]));
                }
            }
        }
        Update {
            snapshot: self.clone(),
            preview,
        }
    }
}
