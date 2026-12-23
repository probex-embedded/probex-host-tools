// SPDX-License-Identifier: BSD-3-Clause
//! When Apple owns the MSC interface, use its raw character device.
use super::{
    msc::{Media, CHUNK, SECTOR},
    unavailable, Failure,
};
use core_foundation::{
    base::{CFType, TCFType},
    string::CFString,
};
use io_kit_sys::*;
use std::{
    fs::{File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, FileTypeExt, OpenOptionsExt},
    },
    ptr,
};

struct Object(u32);
impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: each nonzero owned IOKit reference is released exactly once.
        if self.0 != 0 {
            unsafe {
                IOObjectRelease(self.0);
            }
        }
    }
}

fn disk_name(id: u64) -> Result<Option<String>, Failure> {
    let mut name = None;
    let key = CFString::new("BSD Name");
    // SAFETY: matching is consumed by IOServiceGetMatchingService. Object and
    // CFType own the returned references while we inspect each child.
    unsafe {
        let matching = IORegistryEntryIDMatching(id);
        if matching.is_null() {
            return Err(unavailable("IOKit USB match failed"));
        }
        let root = Object(IOServiceGetMatchingService(0, matching));
        if root.0 == 0 {
            return Ok(None);
        }
        let mut iter = Object(0);
        if IORegistryEntryCreateIterator(
            root.0,
            keys::kIOServicePlane,
            kIORegistryIterateRecursively,
            &mut iter.0,
        ) != 0
        {
            return Ok(None);
        }
        loop {
            let child = Object(IOIteratorNext(iter.0));
            if child.0 == 0 {
                break;
            }
            if IOObjectConformsTo(child.0, c"IOMedia".as_ptr()) == 0 {
                continue;
            }
            let raw =
                IORegistryEntryCreateCFProperty(child.0, key.as_concrete_TypeRef(), ptr::null(), 0);
            if raw.is_null() {
                continue;
            }
            let Some(value) = CFType::wrap_under_create_rule(raw).downcast_into::<CFString>()
            else {
                continue;
            };
            let value = value.to_string();
            if value
                .strip_prefix("disk")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                && name.replace(value).is_some()
            {
                return Err(unavailable("multiple disks under the selected USB loader"));
            }
        }
        if IOIteratorIsValid(iter.0) == 0 {
            return Ok(None);
        }
    }
    Ok(name)
}

pub(super) fn open(info: &nusb::DeviceInfo) -> Result<Option<Box<dyn Media>>, Failure> {
    let id = info.registry_entry_id();
    let Some(name) = disk_name(id)? else {
        return Ok(None);
    };
    let raw = format!("/dev/r{name}");
    let acquire = || {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_EXCL | libc::O_NOFOLLOW)
            .open(&raw)
    };
    let mut result = acquire();
    if matches!(&result,Err(e) if e.raw_os_error()==Some(libc::EBUSY))
        && disk_name(id)?.as_ref() == Some(&name)
    {
        // Disk Arbitration may have mounted this specific loader automatically.
        let status = std::process::Command::new("/usr/sbin/diskutil")
            .args(["unmountDisk", &format!("/dev/{name}")])
            .output();
        if status.is_ok_and(|s| s.status.success()) && disk_name(id)?.as_ref() == Some(&name) {
            result = acquire();
        }
    }
    let file = match result {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(unavailable(format!(
                "open HPMBOOT {raw} (sudo may be required): {e}"
            )))
        }
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.file_type().is_char_device())
        || disk_name(id)?.as_ref() != Some(&name)
    {
        return Err(unavailable("HPMBOOT device changed"));
    }
    Ok(Some(Box::new(Disk(file))))
}

struct Disk(File);
#[repr(align(4096))]
struct Aligned([u8; CHUNK]);

impl Media for Disk {
    fn method(&self) -> &'static str {
        "USB MSC (macOS raw media)"
    }
    fn capacity(&mut self) -> Result<(u64, u32), Failure> {
        let mut size = 0u32;
        let mut count = 0u64;
        let fd = self.0.as_raw_fd();
        // SAFETY: Darwin sys/disk.h DKIOCGETBLOCKSIZE and DKIOCGETBLOCKCOUNT
        // take writable uint32_t and uint64_t respectively.
        unsafe {
            if libc::ioctl(fd, 0x40046418, &mut size) != 0
                || libc::ioctl(fd, 0x40086419, &mut count) != 0
            {
                return Err(unavailable(format!(
                    "HPMBOOT geometry: {}",
                    std::io::Error::last_os_error()
                )));
            }
        }
        Ok((count, size))
    }
    fn read_sector(&mut self, lba: u32, sector: &mut [u8; SECTOR]) -> Result<(), Failure> {
        let mut buf = Aligned([0; CHUNK]);
        let n = self
            .0
            .read_at(&mut buf.0[..SECTOR], u64::from(lba) * SECTOR as u64)
            .map_err(|e| unavailable(format!("MSC read: {e}")))?;
        if n != SECTOR {
            return Err(unavailable("short MSC read"));
        }
        sector.copy_from_slice(&buf.0[..SECTOR]);
        Ok(())
    }
    fn write_sectors(&mut self, lba: u32, data: &mut [u8]) -> Result<(), Failure> {
        let mut buf = Aligned([0; CHUNK]);
        buf.0[..data.len()].copy_from_slice(data);
        let n = self
            .0
            .write_at(&buf.0[..data.len()], u64::from(lba) * SECTOR as u64)
            .map_err(|e| unavailable(format!("MSC write: {e}")))?;
        if n != data.len() {
            return Err(unavailable("short MSC write"));
        }
        Ok(())
    }
}
