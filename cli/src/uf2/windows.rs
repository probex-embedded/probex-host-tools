// SPDX-License-Identifier: BSD-3-Clause
//! Address the disk interface below this USB devnode, never a drive letter.
use super::{
    msc::{Media, Scsi, CHUNK},
    unavailable, Failure,
};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::AsRawHandle,
    },
    ptr,
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::*,
    Storage::IscsiDisc::*,
    System::{Ioctl::GUID_DEVINTERFACE_DISK, IO::DeviceIoControl},
};

pub(super) fn open(info: &nusb::DeviceInfo) -> Result<Option<Box<dyn Media>>, Failure> {
    // USB composite device -> USBSTOR interface -> disk PDO.
    let id: Vec<u16> = info.instance_id().encode_wide().chain([0]).collect();
    let mut root = 0;
    let mut paths = Vec::new();
    // SAFETY: Config Manager receives NUL-terminated IDs, writable local
    // DEVINST slots, and UTF-16 buffers sized in code units per its API.
    unsafe {
        if CM_Locate_DevNodeW(&mut root, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return Ok(None);
        }
        let mut nodes = vec![root];
        while let Some(node) = nodes.pop() {
            let mut child = 0;
            if CM_Get_Child(&mut child, node, 0) == CR_SUCCESS {
                loop {
                    nodes.push(child);
                    if CM_Get_Sibling(&mut child, child, 0) != CR_SUCCESS {
                        break;
                    }
                }
            }
            let mut instance = [0u16; MAX_DEVICE_ID_LEN as usize];
            if CM_Get_Device_IDW(node, instance.as_mut_ptr(), MAX_DEVICE_ID_LEN, 0) != CR_SUCCESS {
                return Ok(None);
            }
            let mut len = 0;
            let guid = &GUID_DEVINTERFACE_DISK;
            if CM_Get_Device_Interface_List_SizeW(
                &mut len,
                guid,
                instance.as_ptr(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return Ok(None);
            }
            if len <= 1 {
                continue;
            }
            let mut names = vec![0u16; len as usize];
            if CM_Get_Device_Interface_ListW(
                guid,
                instance.as_ptr(),
                names.as_mut_ptr(),
                len,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return Ok(None);
            }
            paths.extend(
                names
                    .split(|c| *c == 0)
                    .filter(|s| !s.is_empty())
                    .map(OsString::from_wide),
            );
        }
    }
    let path = match paths.as_slice() {
        [] => return Ok(None),
        [path] => path,
        _ => return Err(unavailable("multiple disks under the selected USB loader")),
    };
    let file=OpenOptions::new().read(true).write(true).open(path).map_err(|e| {
        unavailable(format!("open HPMBOOT disk for SCSI pass-through (administrator access may be required): {e}"))
    })?;
    Ok(Some(Box::new(Disk(file))))
}

struct Disk(File);
#[repr(align(4096))]
struct Aligned([u8; CHUNK]);

impl Scsi for Disk {
    fn command(&mut self, cdb: [u8; 10], data: &mut [u8]) -> Result<(), Failure> {
        let mut buffer = Aligned([0; CHUNK]);
        let write = cdb[0] == 0x2a;
        if write {
            buffer.0[..data.len()].copy_from_slice(data);
        }
        let size = size_of::<SCSI_PASS_THROUGH_DIRECT>();
        let mut cmd = SCSI_PASS_THROUGH_DIRECT {
            Length: size as u16,
            CdbLength: 10,
            DataTransferLength: data.len() as u32,
            DataIn: if write {
                SCSI_IOCTL_DATA_OUT
            } else {
                SCSI_IOCTL_DATA_IN
            } as u8,
            TimeOutValue: 5,
            DataBuffer: buffer.0.as_mut_ptr().cast(),
            ..Default::default()
        };
        cmd.Cdb[..10].copy_from_slice(&cdb);
        let packet = ptr::addr_of_mut!(cmd).cast();
        let mut returned = 0;
        // SAFETY: synchronous call. The in/out packet and page-aligned transfer
        // storage stay live, and every CDB is limited to CHUNK bytes.
        let ok = unsafe {
            DeviceIoControl(
                self.0.as_raw_handle(),
                IOCTL_SCSI_PASS_THROUGH_DIRECT,
                packet,
                size as u32,
                packet,
                size as u32,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(unavailable(format!(
                "HPMBOOT SCSI {:#x}: {}",
                cdb[0],
                std::io::Error::last_os_error()
            )));
        }
        if returned < size as u32
            || cmd.ScsiStatus != 0
            || cmd.DataTransferLength != data.len() as u32
        {
            return Err(unavailable(format!(
                "SCSI {:#x} failed: status {}, transferred {} bytes",
                cdb[0], cmd.ScsiStatus, cmd.DataTransferLength
            )));
        }
        if !write {
            data.copy_from_slice(&buffer.0[..data.len()]);
        }
        Ok(())
    }
}
