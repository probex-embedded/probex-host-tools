// SPDX-License-Identifier: BSD-3-Clause

//! Fixed-size ProbeX CPU trace records and stream decoding.
//!
//! The target-side ABI is defined by `firmware/include/probex_cpu_trace.h`.
//! Records are intentionally small and self-identifying so an RTT consumer can
//! resynchronize after a partial read or a dropped byte.

use serde::{Deserialize, Serialize};

pub const CPU_TRACE_MAGIC: u32 = 0x5443_5850; // "PXCT", little-endian
pub const CPU_TRACE_VERSION: u16 = 1;
pub const CPU_TRACE_RECORD_BYTES: usize = 32;
pub const CPU_TRACE_TASK_NONE: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuTraceEventKind {
    TaskSwitch,
    IsrEnter,
    IsrExit,
    Marker,
    TaskReady,
    TaskBlocked,
    TaskSuspended,
    Overflow,
    Unknown(u16),
}

impl CpuTraceEventKind {
    fn from_raw(value: u16) -> Self {
        match value {
            1 => Self::TaskSwitch,
            2 => Self::IsrEnter,
            3 => Self::IsrExit,
            4 => Self::Marker,
            5 => Self::TaskReady,
            6 => Self::TaskBlocked,
            7 => Self::TaskSuspended,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuTraceEvent {
    pub kind: CpuTraceEventKind,
    pub sequence: u64,
    pub timestamp_cycles: u64,
    pub task_id: u16,
    pub core_id: u8,
    pub state: u8,
    pub arg: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuTraceStats {
    pub events: u64,
    pub lost_records: u64,
    #[serde(default)]
    pub overflow_notifications: u64,
    #[serde(default)]
    pub target_drop_count: Option<u32>,
    pub duplicate_records: u64,
    pub malformed_records: u64,
    pub ignored_bytes: u64,
    pub buffered_bytes: usize,
}

#[derive(Debug, Default)]
pub struct CpuTraceDecoder {
    buffer: Vec<u8>,
    expected_sequence: Option<u64>,
    stats: CpuTraceStats,
}

impl CpuTraceDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stats(&self) -> CpuTraceStats {
        CpuTraceStats {
            buffered_bytes: self.buffer.len(),
            ..self.stats
        }
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
        self.expected_sequence = None;
        self.stats = CpuTraceStats::default();
    }

    /// Feed arbitrary RTT bytes and return every complete, valid record.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<CpuTraceEvent> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        loop {
            while self.buffer.len() >= 4
                && u32::from_le_bytes(self.buffer[..4].try_into().expect("four bytes"))
                    != CPU_TRACE_MAGIC
            {
                self.buffer.remove(0);
                self.stats.ignored_bytes += 1;
            }
            if self.buffer.len() < CPU_TRACE_RECORD_BYTES {
                break;
            }
            let record = &self.buffer[..CPU_TRACE_RECORD_BYTES];
            let version = u16::from_le_bytes(record[4..6].try_into().expect("two bytes"));
            if version != CPU_TRACE_VERSION {
                self.buffer.drain(..CPU_TRACE_RECORD_BYTES);
                self.stats.malformed_records += 1;
                continue;
            }
            let sequence = u64::from_le_bytes(record[8..16].try_into().expect("eight bytes"));
            let event = CpuTraceEvent {
                kind: CpuTraceEventKind::from_raw(u16::from_le_bytes(
                    record[6..8].try_into().expect("two bytes"),
                )),
                sequence,
                timestamp_cycles: u64::from_le_bytes(
                    record[16..24].try_into().expect("eight bytes"),
                ),
                task_id: u16::from_le_bytes(record[24..26].try_into().expect("two bytes")),
                core_id: record[26],
                state: record[27],
                arg: u32::from_le_bytes(record[28..32].try_into().expect("four bytes")),
            };
            self.buffer.drain(..CPU_TRACE_RECORD_BYTES);
            self.stats.events += 1;
            if let Some(expected) = self.expected_sequence {
                if sequence > expected {
                    self.stats.lost_records += sequence - expected;
                } else if sequence < expected {
                    self.stats.duplicate_records += 1;
                    events.push(event);
                    continue;
                }
            }
            self.expected_sequence = Some(sequence.saturating_add(1));
            events.push(event);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(sequence: u64, kind: u16, cycles: u64, task: u16, core: u8) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(CPU_TRACE_RECORD_BYTES);
        bytes.extend_from_slice(&CPU_TRACE_MAGIC.to_le_bytes());
        bytes.extend_from_slice(&CPU_TRACE_VERSION.to_le_bytes());
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&sequence.to_le_bytes());
        bytes.extend_from_slice(&cycles.to_le_bytes());
        bytes.extend_from_slice(&task.to_le_bytes());
        bytes.push(core);
        bytes.push(1);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes
    }

    #[test]
    fn partial_records_are_buffered_until_complete() {
        let mut decoder = CpuTraceDecoder::new();
        let bytes = record(1, 1, 100, 3, 0);
        assert!(decoder.feed(&bytes[..13]).is_empty());
        assert_eq!(decoder.stats().buffered_bytes, 13);
        let events = decoder.feed(&bytes[13..]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, CpuTraceEventKind::TaskSwitch);
        assert_eq!(events[0].task_id, 3);
        assert_eq!(decoder.stats().lost_records, 0);
    }

    #[test]
    fn gap_and_duplicate_sequences_are_reported() {
        let mut decoder = CpuTraceDecoder::new();
        let events = decoder.feed(
            &[
                record(1, 1, 100, 1, 0),
                record(4, 2, 200, 0, 0),
                record(4, 2, 201, 0, 0),
            ]
            .concat(),
        );
        assert_eq!(events.len(), 3);
        let stats = decoder.stats();
        assert_eq!(stats.lost_records, 2);
        assert_eq!(stats.duplicate_records, 1);
    }

    #[test]
    fn resynchronizes_after_noise_and_invalid_version() {
        let mut decoder = CpuTraceDecoder::new();
        let mut bad = record(1, 1, 100, 1, 0);
        bad[4] = 9;
        let events = decoder.feed(&[b"noise".as_slice(), &bad, &record(1, 1, 100, 1, 0)].concat());
        assert_eq!(events.len(), 1);
        assert_eq!(decoder.stats().malformed_records, 1);
        assert!(decoder.stats().ignored_bytes > 0);
    }
}

/// The legacy bench format has no magic. Detect it only at stream start.
/// Callers with a known producer can bypass the ambiguous prefix entirely.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemViewFormat {
    #[default]
    Auto,
    Fixed,
    Variable,
}

#[derive(Debug, Default)]
pub struct SystemViewDecoder {
    format: SystemViewFormat,
    buffer: Vec<u8>,
    sequence: u64,
    timestamp: u64,
    stats: CpuTraceStats,
}

enum PacketError {
    Incomplete,
    Malformed,
}

type VariableRecord = (CpuTraceEventKind, u16, u8, u32, u64, usize);

impl SystemViewDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_format(format: SystemViewFormat) -> Self {
        Self {
            format,
            ..Self::default()
        }
    }

    pub fn stats(&self) -> CpuTraceStats {
        CpuTraceStats {
            buffered_bytes: self.buffer.len(),
            ..self.stats
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<CpuTraceEvent> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        loop {
            if self.buffer.is_empty() {
                break;
            }
            if self.format == SystemViewFormat::Auto {
                let prefix = &self.buffer[..self.buffer.len().min(4)];
                if !(1..24).contains(&prefix[0]) || prefix[1..].iter().any(|&b| b != 0) {
                    self.format = SystemViewFormat::Variable;
                } else if prefix.len() < 4 {
                    break;
                } else {
                    self.format = SystemViewFormat::Fixed;
                }
            }
            if self.format == SystemViewFormat::Fixed {
                if self.buffer.len() < 16 {
                    break;
                }
                let record = &self.buffer[..16];
                let id = u16::from_le_bytes(record[0..2].try_into().expect("two bytes"));
                let timestamp = u32::from_le_bytes(record[4..8].try_into().expect("four bytes"));
                let a0 = u32::from_le_bytes(record[8..12].try_into().expect("four bytes"));
                let a1 = u32::from_le_bytes(record[12..16].try_into().expect("four bytes"));
                let (kind, task_id, state, arg) = match id {
                    0x0004 => (
                        CpuTraceEventKind::TaskSwitch,
                        u16::try_from(a0).unwrap_or(CPU_TRACE_TASK_NONE),
                        1,
                        0,
                    ),
                    0x0005 => (
                        CpuTraceEventKind::TaskBlocked,
                        u16::try_from(a0).unwrap_or(CPU_TRACE_TASK_NONE),
                        3,
                        0,
                    ),
                    0x0002 => (CpuTraceEventKind::IsrEnter, CPU_TRACE_TASK_NONE, 1, a0),
                    0x0003 => (CpuTraceEventKind::IsrExit, CPU_TRACE_TASK_NONE, 2, a0),
                    0x0010 => (CpuTraceEventKind::TaskSwitch, CPU_TRACE_TASK_NONE, 1, 0),
                    0x0016 | 0x000a => (
                        CpuTraceEventKind::Marker,
                        CPU_TRACE_TASK_NONE,
                        0,
                        u32::from(id),
                    ),
                    _ => (CpuTraceEventKind::Unknown(id), CPU_TRACE_TASK_NONE, 0, a1),
                };
                self.buffer.drain(..16);
                self.timestamp = self.unwrap_timestamp(timestamp);
                self.sequence += 1;
                events.push(CpuTraceEvent {
                    kind,
                    sequence: self.sequence,
                    timestamp_cycles: self.timestamp,
                    task_id,
                    core_id: 0,
                    state,
                    arg,
                });
                self.stats.events += 1;
                continue;
            }

            let (kind, task_id, state, arg, delta, consumed) = match self.variable_record() {
                Ok(record) => record,
                Err(PacketError::Incomplete) => break,
                Err(PacketError::Malformed) => {
                    self.buffer.remove(0);
                    self.stats.ignored_bytes += 1;
                    self.stats.malformed_records += 1;
                    continue;
                }
            };
            // Sync is ten zero bytes. Zero-delta NOP pairs carry no event.
            let id = self.buffer[0];
            self.buffer.drain(..consumed);
            if id == 0 && delta == 0 {
                continue;
            }
            if kind == CpuTraceEventKind::Overflow {
                // The SDK can report a cumulative counter from before attach.
                // Keep the wire value separate from sequence gaps in PXCT.
                self.stats.overflow_notifications += 1;
                self.stats.target_drop_count = Some(arg);
            }
            self.timestamp = self.timestamp.saturating_add(delta);
            self.sequence += 1;
            events.push(CpuTraceEvent {
                kind,
                sequence: self.sequence,
                timestamp_cycles: self.timestamp,
                task_id,
                core_id: 0,
                state,
                arg,
            });
            self.stats.events += 1;
        }
        events
    }

    fn unwrap_timestamp(&self, raw: u32) -> u64 {
        let low = self.timestamp as u32;
        if self.timestamp == 0 {
            u64::from(raw)
        } else if raw < low {
            self.timestamp
                .saturating_add((1u64 << 32) - u64::from(low))
                .saturating_add(u64::from(raw))
        } else {
            self.timestamp
                .saturating_sub(u64::from(low))
                .saturating_add(u64::from(raw))
        }
    }

    fn variable_record(&self) -> Result<VariableRecord, PacketError> {
        use CpuTraceEventKind::*;
        let (id, mut position) = self.varint(0)?;
        let mut read = || {
            let (value, next) = self.varint(position)?;
            position = next;
            Ok::<_, PacketError>(value)
        };
        let task = |value: u32| u16::try_from(value).unwrap_or(CPU_TRACE_TASK_NONE);
        let (kind, task_id, state, arg) = match id {
            0 | 10 | 11 | 20 => (Marker, CPU_TRACE_TASK_NONE, 1, 0),
            3 | 18 => (IsrExit, CPU_TRACE_TASK_NONE, 2, 0),
            5 => (TaskBlocked, CPU_TRACE_TASK_NONE, 2, 0),
            17 => (TaskSwitch, CPU_TRACE_TASK_NONE, 1, 0),
            2 => (IsrEnter, CPU_TRACE_TASK_NONE, 1, read()?),
            4 => (TaskSwitch, task(read()?), 1, 0),
            6 => (TaskReady, task(read()?), 1, 0),
            7 => (TaskBlocked, task(read()?), 3, read()?),
            1 => (Overflow, CPU_TRACE_TASK_NONE, 0, read()?),
            8 | 12 | 15 | 16 | 19 => (Marker, CPU_TRACE_TASK_NONE, 1, read()?),
            9 | 14 | 22 => {
                // TASK_INFO and MODULEDESC prefix the string with two integers.
                if id != 14 {
                    read()?;
                    read()?;
                }
                let first = *self.buffer.get(position).ok_or(PacketError::Incomplete)?;
                position += 1;
                let length = if first == 255 {
                    let bytes = self
                        .buffer
                        .get(position..position + 2)
                        .ok_or(PacketError::Incomplete)?;
                    position += 2;
                    usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))
                } else {
                    usize::from(first)
                };
                position += length;
                (Marker, CPU_TRACE_TASK_NONE, 0, id)
            }
            21 => {
                for _ in 0..4 {
                    read()?;
                }
                (Marker, CPU_TRACE_TASK_NONE, 0, id)
            }
            13 | 23 => {
                read()?;
                read()?;
                (Marker, CPU_TRACE_TASK_NONE, 1, id)
            }
            // Extended packets carry a byte count. Their payload can contain
            // arbitrary bytes, including sequences resembling scheduler events.
            24.. => {
                let length = read()?;
                if length > 0x3fff {
                    return Err(PacketError::Malformed);
                }
                position += length as usize;
                (Marker, CPU_TRACE_TASK_NONE, 0, id)
            }
        };
        let (delta, end) = self.varint(position)?;
        Ok((kind, task_id, state, arg, u64::from(delta), end))
    }

    fn varint(&self, mut position: usize) -> Result<(u32, usize), PacketError> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = *self.buffer.get(position).ok_or(PacketError::Incomplete)?;
            if shift == 28 && byte > 0x0f {
                return Err(PacketError::Malformed);
            }
            position += 1;
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok((value, position));
            }
        }
        Err(PacketError::Malformed)
    }
}

#[cfg(test)]
mod systemview_tests {
    use super::*;

    fn record(id: u16, timestamp: u32, a0: u32, a1: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(16);
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&timestamp.to_le_bytes());
        bytes.extend_from_slice(&a0.to_le_bytes());
        bytes.extend_from_slice(&a1.to_le_bytes());
        bytes
    }

    #[test]
    fn decodes_systemview_task_and_isr_records() {
        let mut decoder = SystemViewDecoder::new();
        let events = decoder.feed(
            &[
                record(0x0016, 100, 0, 0),
                record(0x000a, 200, 0, 0),
                record(0x0004, 350, 0x11, 0),
                record(0x0002, 400, 0x11, 0),
                record(0x0003, 425, 0x11, 0),
                record(0x0005, 500, 0x11, 0),
                record(0x0010, 600, 0, 0),
            ]
            .concat(),
        );
        assert_eq!(events.len(), 7);
        assert_eq!(events[2].kind, CpuTraceEventKind::TaskSwitch);
        assert_eq!(events[2].task_id, 0x11);
        assert_eq!(events[3].kind, CpuTraceEventKind::IsrEnter);
        assert_eq!(events[4].kind, CpuTraceEventKind::IsrExit);
        assert_eq!(events[6].task_id, CPU_TRACE_TASK_NONE);
        assert_eq!(decoder.stats().events, 7);
    }

    #[test]
    fn extended_packets_preserve_timing_across_every_split() {
        let stream = [
            2, 15, 1, 18, 3, 26, 3, 4, 1, 10, 2, 0x80, 1, 0, 0x81, 1, 4, 9, 1,
        ];
        for split in 0..=stream.len() {
            let mut decoder = SystemViewDecoder::new();
            let mut events = decoder.feed(&stream[..split]);
            events.extend(decoder.feed(&stream[split..]));
            assert_eq!(events.len(), 5);
            assert_eq!(events[1].kind, CpuTraceEventKind::IsrExit);
            assert_eq!(events[2].arg, 26);
            assert_eq!(events[3].arg, 128);
            assert_eq!(events[4].timestamp_cycles, 136);
            assert_eq!(decoder.stats().malformed_records, 0);
            assert_eq!(decoder.stats().buffered_bytes, 0);
        }
    }

    #[test]
    fn rejects_overflowing_varints_and_oversized_packets() {
        for bytes in [&[0xff, 0xff, 0xff, 0xff, 0x10][..], &[26, 0x80, 0x80, 1]] {
            let mut decoder = SystemViewDecoder::new();
            decoder.feed(bytes);
            assert!(decoder.stats().malformed_records > 0);
        }
    }

    #[test]
    fn preserves_framing_across_every_rtt_split() {
        let fixed = [record(4, 7, 1, 0), record(3, 8, 0, 0)].concat();
        let mut wire = vec![0; 10];
        wire.extend_from_slice(&[
            10, 1, 9, 1, 4, 2, 65, 66, 2, 14, 255, 0, 1, 67, 3, 21, 1, 2, 3, 4, 1, 22, 5, 6, 0, 1,
            23, 2, 3, 1, 1, 7, 1, 127, 2, 4, 8, 1, 4, 5, 3,
        ]);
        for stream in [&fixed, &wire] {
            let expected = SystemViewDecoder::new().feed(stream);
            for split in 0..=stream.len() {
                let mut d = SystemViewDecoder::new();
                let mut got = d.feed(&stream[..split]);
                got.extend(d.feed(&stream[split..]));
                assert_eq!(got, expected);
                assert_eq!(d.stats().buffered_bytes, 0);
                assert_eq!(d.stats().ignored_bytes, 0);
            }
        }
        let mut d = SystemViewDecoder::new();
        let events = d.feed(&wire);
        assert_eq!(events.len(), 9);
        assert_eq!(events.last().unwrap().task_id, 5);
        assert_eq!(events.last().unwrap().timestamp_cycles, 14);
        assert_eq!(d.stats().overflow_notifications, 1);
        assert_eq!(d.stats().target_drop_count, Some(7));
        d.feed(&[1, 9, 1]);
        assert_eq!(d.stats().overflow_notifications, 2);
        assert_eq!(d.stats().target_drop_count, Some(9));
        assert_eq!(d.stats().lost_records, 0);
    }

    #[test]
    fn explicit_wire_format_disambiguates_zero_values() {
        let mut d = SystemViewDecoder::with_format(SystemViewFormat::Variable);
        let events = d.feed(&[4, 0, 0, 0, 0, 3, 1]);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].kind, CpuTraceEventKind::IsrExit);
    }

    #[test]
    fn decodes_variable_length_systemview_packets() {
        let mut decoder = SystemViewDecoder::new();
        // TASK_START_EXEC(task=1, dt=10), ISR_ENTER(vector=15, dt=5),
        // ISR_EXIT(dt=8), TASK_STOP_EXEC(dt=3), IDLE(dt=20)
        let events = decoder.feed(&[4, 1, 10, 2, 15, 5, 3, 8, 5, 3, 17, 20]);
        assert_eq!(events.len(), 5);
        assert_eq!(events[0].kind, CpuTraceEventKind::TaskSwitch);
        assert_eq!(events[0].task_id, 1);
        assert_eq!(events[1].kind, CpuTraceEventKind::IsrEnter);
        assert_eq!(events[1].arg, 15);
        assert_eq!(events[2].kind, CpuTraceEventKind::IsrExit);
        assert_eq!(events[3].kind, CpuTraceEventKind::TaskBlocked);
        assert_eq!(events[4].task_id, CPU_TRACE_TASK_NONE);
        assert_eq!(events[4].timestamp_cycles, 46);
    }

    #[test]
    fn fixed_systemview_timestamp_rollover_continues_monotonically() {
        let mut decoder = SystemViewDecoder::new();
        let events = decoder.feed(
            &[
                record(0x0004, u32::MAX - 10, 1, 0),
                record(0x0004, 20, 2, 0),
            ]
            .concat(),
        );
        assert_eq!(events.len(), 2);
        assert!(events[1].timestamp_cycles > events[0].timestamp_cycles);
        assert_eq!(events[1].task_id, 2);
    }
}
