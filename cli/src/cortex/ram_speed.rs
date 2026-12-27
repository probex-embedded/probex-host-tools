// SPDX-License-Identifier: BSD-3-Clause
//! Cortex-M RAM throughput via the same MEM-AP operations as read and write.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use probex_proto::RamSpeed;

use super::{refused, ArmLink, ArmSession, Failure};

pub(super) fn run(
    session: &mut ArmSession,
    link: ArmLink,
    addr: u32,
    len: u32,
    runs: u32,
) -> Result<(), Failure> {
    let stop = crate::periodic::interrupt()?;
    let speed = measure(session, addr, len, runs, &stop)?;
    if crate::output::capturing() {
        let mut result = serde_json::to_value(&speed).map_err(refused)?;
        result["method"] = "auto".into();
        result["backend"] = "mem-ap".into();
        result["transport"] = if matches!(link, ArmLink::Swd) {
            "swd"
        } else {
            "arm-jtag"
        }
        .into();
        result["ap"] = session.ap.into();
        result["clock_hz"] = session.hz.into();
        crate::outln!("{result}");
        Ok(())
    } else {
        crate::commands::report_ram_speed(&speed, "auto (MEM-AP)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Halted,
    Running { debug_enabled: bool },
}

trait Target {
    fn state(&mut self) -> Result<State, Failure>;
    fn halt(&mut self) -> Result<(), Failure>;
    fn resume(&mut self, debug_enabled: bool) -> Result<(), Failure>;
    fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>, Failure>;
    fn write(&mut self, addr: u32, data: Vec<u8>) -> Result<(), Failure>;
}

impl Target for ArmSession {
    fn state(&mut self) -> Result<State, Failure> {
        let status = self.status()?;
        Ok(if status.halted {
            State::Halted
        } else {
            State::Running {
                debug_enabled: status.debug_enabled,
            }
        })
    }

    fn halt(&mut self) -> Result<(), Failure> {
        if !self.client.arm_core_halt(self.id, self.hz, self.ap)?.halted {
            return Err(refused("Cortex-M did not halt for RAM measurement"));
        }
        Ok(())
    }

    fn resume(&mut self, debug_enabled: bool) -> Result<(), Failure> {
        let resumed = self.client.arm_core_resume(self.id, self.hz, self.ap)?;
        if resumed.halted {
            return Err(refused("Cortex-M still halted after RAM measurement"));
        }
        // The normal resume operation leaves halting debug enabled.
        if !debug_enabled && resumed.debug_enabled {
            const DHCSR: u32 = 0xe000_edf0;
            const DBGKEY: u32 = 0xa05f_0000;
            self.write(DHCSR, DBGKEY.to_le_bytes().to_vec())?;
            if self.status()?.debug_enabled {
                return Err(refused("Cortex-M halting debug remains enabled"));
            }
        }
        Ok(())
    }

    fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>, Failure> {
        Ok(self
            .client
            .arm_mem_read(self.id, self.hz, self.ap, addr, len / 4)?)
    }

    fn write(&mut self, addr: u32, data: Vec<u8>) -> Result<(), Failure> {
        Ok(self
            .client
            .arm_mem_write(self.id, self.hz, self.ap, addr, data)?)
    }
}

fn check_stop(stop: &AtomicBool) -> Result<(), Failure> {
    if stop.load(Ordering::Relaxed) {
        return Err(refused("RAM measurement interrupted"));
    }
    Ok(())
}

fn measure(
    target: &mut impl Target,
    addr: u32,
    len: u32,
    runs: u32,
    stop: &AtomicBool,
) -> Result<RamSpeed, Failure> {
    let initial = target.state()?;
    if initial != State::Halted {
        target.halt()?;
    }
    let mut safe_to_resume = true;
    let result = (|| {
        let original = target.read(addr, len)?;
        if original.len() != len as usize {
            return Err(refused("short RAM backup"));
        }
        check_stop(stop)?;
        // Make every byte differ from the backup, including on zero-filled SRAM.
        let pattern: Vec<_> = original
            .iter()
            .enumerate()
            .map(|(i, byte)| byte ^ ((i % 255 + 1) as u8))
            .collect();

        // Even a failed first write may have changed part of the range.
        safe_to_resume = false;
        let timed = (|| {
            let mut writes = Duration::ZERO;
            let mut reads = Duration::ZERO;
            for _ in 0..runs {
                check_stop(stop)?;
                let data = pattern.clone();
                let start = Instant::now();
                target.write(addr, data)?;
                writes += start.elapsed();
            }
            for _ in 0..runs {
                check_stop(stop)?;
                let start = Instant::now();
                let data = target.read(addr, len)?;
                reads += start.elapsed();
                if data != pattern {
                    return Err(refused("RAM test pattern failed readback verification"));
                }
            }
            let bytes = f64::from(len) * f64::from(runs);
            if writes.is_zero() || reads.is_zero() {
                return Err(refused("RAM measurement too short for the host timer"));
            }
            Ok((bytes / writes.as_secs_f64(), bytes / reads.as_secs_f64()))
        })();

        let restore = target.write(addr, original.clone()).and_then(|()| {
            if target.read(addr, len)? == original {
                Ok(())
            } else {
                Err(refused(
                    "original RAM contents failed readback verification",
                ))
            }
        });
        if let Err(err) = restore {
            let error = err.context("RAM restoration failed, leaving core halted".into());
            return Err(match timed {
                Err(first) => error.context(first.message),
                Ok(_) => error,
            });
        }
        safe_to_resume = true;
        let (write_bytes_per_second, read_bytes_per_second) = timed?;
        check_stop(stop)?;
        Ok(RamSpeed {
            addr: u64::from(addr),
            len,
            runs,
            write_bytes_per_second,
            read_bytes_per_second,
            verified: true,
            restored: true,
        })
    })();
    if let (State::Running { debug_enabled }, true) = (initial, safe_to_resume) {
        if let Err(err) = target.resume(debug_enabled) {
            let error = err.context("automatic resume after RAM measurement failed".into());
            return Err(match result {
                Err(first) => error.context(first.message),
                Ok(_) => error,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        state: State,
        bytes: Vec<u8>,
        reads: u8,
        writes: u8,
        resumes: u8,
        short_read: u8,
        failed_write: u8,
        corrupt_read: u8,
        fail_resume: bool,
        stop: std::sync::Arc<AtomicBool>,
        interrupt: bool,
    }

    impl Fake {
        fn new(state: State) -> Self {
            Self {
                state,
                bytes: (0..=255).collect(),
                reads: 0,
                writes: 0,
                resumes: 0,
                short_read: 0,
                failed_write: 0,
                corrupt_read: 0,
                fail_resume: false,
                stop: std::sync::Arc::new(AtomicBool::new(false)),
                interrupt: false,
            }
        }

        fn run(&mut self) -> Result<RamSpeed, Failure> {
            let stop = self.stop.clone();
            measure(self, 0x2000_0000, 256, 3, &stop)
        }
    }

    impl Target for Fake {
        fn state(&mut self) -> Result<State, Failure> {
            Ok(self.state)
        }
        fn halt(&mut self) -> Result<(), Failure> {
            assert_ne!(self.state, State::Halted);
            self.state = State::Halted;
            Ok(())
        }
        fn resume(&mut self, debug_enabled: bool) -> Result<(), Failure> {
            self.resumes += 1;
            assert_eq!(self.bytes, (0..=255).collect::<Vec<u8>>());
            if self.fail_resume {
                return Err(refused("resume error"));
            }
            self.state = State::Running { debug_enabled };
            Ok(())
        }
        fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>, Failure> {
            assert_eq!(self.state, State::Halted);
            assert_eq!((addr, len), (0x2000_0000, 256));
            self.reads += 1;
            let mut v = self.bytes.clone();
            if self.reads == self.short_read {
                v.pop();
            }
            if self.reads == self.corrupt_read {
                v[0] ^= 1;
            }
            Ok(v)
        }
        fn write(&mut self, addr: u32, data: Vec<u8>) -> Result<(), Failure> {
            assert_eq!(self.state, State::Halted);
            assert_eq!((addr, data.len()), (0x2000_0000, 256));
            self.writes += 1;
            if self.interrupt {
                self.stop.store(true, Ordering::Relaxed);
            }
            if self.writes == self.failed_write {
                self.bytes[..4].copy_from_slice(&data[..4]);
                return Err(refused("partial write"));
            }
            self.bytes = data;
            Ok(())
        }
    }

    const RUNNING: State = State::Running {
        debug_enabled: false,
    };

    #[test]
    fn restores_data_and_starting_state() {
        for state in [
            RUNNING,
            State::Running {
                debug_enabled: true,
            },
            State::Halted,
        ] {
            let mut t = Fake::new(state);
            let original = t.bytes.clone();
            let speed = t.run().unwrap();
            assert!(speed.verified && speed.restored);
            assert!(
                speed.write_bytes_per_second.is_finite() && speed.read_bytes_per_second.is_finite()
            );
            assert_eq!((speed.addr, speed.len, speed.runs), (0x2000_0000, 256, 3));
            assert_eq!((t.reads, t.writes), (5, 4));
            assert_eq!(t.bytes, original);
            assert_eq!(t.state, state);
            assert_eq!(t.resumes, u8::from(state != State::Halted));
        }
    }

    #[test]
    fn short_backup_never_writes() {
        let mut t = Fake::new(RUNNING);
        t.short_read = 1;
        assert!(t.run().unwrap_err().message.contains("short RAM backup"));
        assert_eq!((t.writes, t.state), (0, RUNNING));
    }

    #[test]
    fn failed_transfer_or_interrupt_still_restores() {
        for case in 0..4 {
            let mut t = Fake::new(RUNNING);
            match case {
                0 => t.failed_write = 1,
                1 => t.corrupt_read = 2,
                2 => t.short_read = 3,
                _ => t.interrupt = true,
            }
            assert!(t.run().is_err());
            assert_eq!(t.state, RUNNING);
            assert_eq!(t.resumes, 1);
        }
    }

    #[test]
    fn unconfirmed_restore_never_resumes() {
        for case in 0..3 {
            let mut t = Fake::new(RUNNING);
            match case {
                0 => t.failed_write = 4,
                1 => t.corrupt_read = 5,
                _ => {
                    t.failed_write = 1;
                    t.short_read = 2;
                }
            }
            let e = t.run().unwrap_err();
            assert!(e.message.contains("RAM restoration failed"));
            if case == 2 {
                assert!(e.message.contains("partial write"));
            }
            assert_eq!((t.state, t.resumes), (State::Halted, 0));
        }
    }

    #[test]
    fn resume_error_keeps_original_error() {
        let mut t = Fake::new(RUNNING);
        t.failed_write = 1;
        t.fail_resume = true;
        let e = t.run().unwrap_err();
        assert!(e.message.contains("partial write") && e.message.contains("resume error"));
    }

    #[test]
    fn validates_before_opening_and_accepts_shell_commands() {
        let check = |args: &str| {
            let c = crate::shell::parse_command(&format!("ram-speed {args}"))?
                .map_err(Failure::usage)?;
            super::super::check_command(&c)
        };
        assert!(check("20000000 256 --method auto").is_ok());
        assert!(check("20000000 65536 --method auto --runs 20").is_ok());
        for args in [
            "20000000 256 --method sba",
            "20000000 256 --method progbuf",
            "20000000 256 --method abstract",
            "20000001 256 --method auto",
            "fffffffc 256 --method auto",
            "20000000 260 --method auto --runs 21",
            "20000000 260 --method auto --runs 0",
            "20000000 4 --method auto",
            "20000000 258 --method auto",
            "20000000 65540 --method auto",
        ] {
            assert_eq!(check(args).unwrap_err().code(), "usage", "{args}");
        }
    }
}
