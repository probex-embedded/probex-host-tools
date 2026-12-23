// SPDX-License-Identifier: BSD-3-Clause
//! TinyUF2 accepts complete UF2 sectors via SCSI WRITE(10) without FAT writes.
use super::{location, unavailable, Failure};
use nusb::{
    transfer::{Buffer, Bulk, In, Out},
    Endpoint, MaybeFuture,
};
use std::time::{Duration, Instant};

pub(super) const SECTOR: usize = 512;
const TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const CHUNK: usize = 8 * SECTOR; // CFG_TUD_MSC_EP_BUFSIZE

// Unused data clusters beyond INFO, INDEX and CURRENT.UF2 on this GhostFAT disk.
// Flash addresses are carried by the UF2 blocks, never derived from the LBA.
const DATA_LBA: u32 = 8192;

struct Bot {
    input: Endpoint<Bulk, In>,
    output: Endpoint<Bulk, Out>,
    _interface: nusb::Interface,
    tag: u32,
}

fn cbw(tag: u32, cdb: &[u8; 10], size: u32) -> [u8; 31] {
    let mut packet = [0u8; 31];
    packet[..4].copy_from_slice(b"USBC");
    packet[4..8].copy_from_slice(&tag.to_le_bytes());
    packet[8..12].copy_from_slice(&size.to_le_bytes());
    packet[12] = if cdb[0] == 0x2a { 0 } else { 0x80 };
    packet[14] = 10;
    packet[15..25].copy_from_slice(cdb);
    packet
}

fn rw10(op: u8, lba: u32, sectors: u16) -> [u8; 10] {
    let mut cmd = [0; 10];
    cmd[0] = op;
    cmd[2..6].copy_from_slice(&lba.to_be_bytes());
    cmd[7..9].copy_from_slice(&sectors.to_be_bytes());
    cmd
}

fn check_csw(csw: &[u8], tag: u32) -> Result<(), Failure> {
    if csw.len() != 13
        || &csw[..4] != b"USBS"
        || csw[4..8] != tag.to_le_bytes()
        || csw[8..13] != [0; 5]
    {
        return Err(unavailable(format!(
            "MSC command {tag} failed or incomplete, CSW {csw:02x?}"
        )));
    }
    Ok(())
}

impl Bot {
    fn send(&mut self, data: &[u8]) -> Result<(), Failure> {
        let result = self.output.transfer_blocking(data.into(), TIMEOUT);
        result
            .status
            .map_err(|e| unavailable(format!("MSC bulk OUT: {e}")))?;
        if result.actual_len != data.len() {
            return Err(unavailable("short MSC bulk OUT"));
        }
        Ok(())
    }

    fn receive(&mut self, len: usize) -> Result<Buffer, Failure> {
        // IN buffers must be a multiple of the endpoint's max packet size.
        let buf = self
            .input
            .transfer_blocking(Buffer::new(SECTOR), TIMEOUT)
            .into_result()
            .map_err(|e| unavailable(format!("MSC bulk IN: {e}")))?;
        if buf.len() != len {
            return Err(unavailable(format!(
                "MSC expected {len} bytes, got {}",
                buf.len()
            )));
        }
        Ok(buf)
    }

    fn start(&mut self, cdb: [u8; 10], size: usize) -> Result<(), Failure> {
        self.tag += 1;
        self.send(&cbw(self.tag, &cdb, size as u32))
    }

    fn finish(&mut self) -> Result<(), Failure> {
        check_csw(&self.receive(13)?, self.tag)
    }
}
pub(super) trait Scsi {
    fn command(&mut self, cdb: [u8; 10], data: &mut [u8]) -> Result<(), Failure>;
}

impl Scsi for Bot {
    fn command(&mut self, cdb: [u8; 10], data: &mut [u8]) -> Result<(), Failure> {
        self.start(cdb, data.len())?;
        if cdb[0] == 0x2a {
            self.send(data)?;
        } else {
            data.copy_from_slice(&self.receive(data.len())?);
        }
        self.finish()
    }
}

pub(super) trait Media {
    fn capacity(&mut self) -> Result<(u64, u32), Failure>;
    fn read_sector(&mut self, lba: u32, sector: &mut [u8; SECTOR]) -> Result<(), Failure>;
    fn write_sectors(&mut self, lba: u32, data: &mut [u8]) -> Result<(), Failure>;
    fn method(&self) -> &'static str;
}

impl<T: Scsi> Media for T {
    fn capacity(&mut self) -> Result<(u64, u32), Failure> {
        let mut response = [0; 8];
        self.command([0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut response)?;
        let last = u32::from_be_bytes(response[..4].try_into().unwrap());
        let bytes = u32::from_be_bytes(response[4..].try_into().unwrap());
        Ok((u64::from(last) + 1, bytes))
    }
    fn read_sector(&mut self, lba: u32, sector: &mut [u8; SECTOR]) -> Result<(), Failure> {
        self.command(rw10(0x28, lba, 1), sector)
    }
    fn write_sectors(&mut self, lba: u32, data: &mut [u8]) -> Result<(), Failure> {
        self.command(rw10(0x2a, lba, (data.len() / SECTOR) as u16), data)
    }
    fn method(&self) -> &'static str {
        "USB MSC WRITE(10)"
    }
}

fn identify(disk: &mut dyn Media, blocks: u32) -> Result<(), Failure> {
    let (count, size) = disk.capacity()?;
    if size != SECTOR as u32 || count < u64::from(DATA_LBA + blocks) {
        return Err(unavailable("unexpected HPMBOOT capacity or sector size"));
    }
    let mut sector = [0; SECTOR];
    disk.read_sector(0, &mut sector)?;
    let info_lba = info_sector(&sector)?;
    disk.read_sector(info_lba, &mut sector)?;
    if !sector.starts_with(b"TinyUF2 Bootloader ")
        || !String::from_utf8_lossy(&sector)
            .lines()
            .any(|line| line == "Board-ID: hpm5e00evk")
    {
        return Err(unavailable("TinyUF2 board ID mismatch"));
    }
    Ok(())
}

// The first data cluster in the HPM TinyUF2 volume contains INFO_UF2.TXT.
fn info_sector(boot: &[u8]) -> Result<u32, Failure> {
    if boot.len() != SECTOR
        || &boot[3..11] != b"UF2 UF2 "
        || boot[11..13] != [0, 2]
        || &boot[43..50] != b"HPMBOOT"
        || &boot[54..62] != b"FAT16   "
        || boot[510..] != [0x55, 0xaa]
    {
        return Err(unavailable("unexpected TinyUF2 volume header"));
    }
    let word = |i: usize| u16::from_le_bytes([boot[i], boot[i + 1]]) as u32;
    let first = word(14) + u32::from(boot[16]) * word(22) + (word(17) * 32).div_ceil(512);
    if first == 0 || first >= DATA_LBA {
        return Err(unavailable("invalid TinyUF2 data area"));
    }
    Ok(first)
}

fn bulk(info: &nusb::DeviceInfo) -> Result<Bot, Failure> {
    let device = info
        .open()
        .wait()
        .map_err(|e| unavailable(format!("open HPMBOOT: {e}")))?;
    let config = device
        .active_configuration()
        .map_err(|e| unavailable(format!("USB configuration: {e}")))?;
    let msc = config
        .interface_alt_settings()
        .find(|i| {
            i.alternate_setting() == 0 && (i.class(), i.subclass(), i.protocol()) == (8, 6, 0x50)
        })
        .ok_or_else(|| unavailable("missing USB MSC SCSI/Bulk-Only interface"))?;
    let interface = device
        .detach_and_claim_interface(msc.interface_number())
        .wait()
        .map_err(|e| unavailable(format!("claim HPMBOOT MSC: {e}")))?;
    Ok(Bot {
        input: interface
            .endpoint::<Bulk, In>(0x81)
            .map_err(|e| unavailable(format!("MSC IN: {e}")))?,
        output: interface
            .endpoint::<Bulk, Out>(0x01)
            .map_err(|e| unavailable(format!("MSC OUT: {e}")))?,
        _interface: interface,
        tag: 0,
    })
}

fn connect(port: &str) -> Result<Box<dyn Media>, Failure> {
    let start = Instant::now();
    let mut reason = String::from("device not found");
    while start.elapsed() < Duration::from_secs(15) {
        let devices = nusb::list_devices()
            .wait()
            .map_err(|e| unavailable(format!("USB enumeration: {e}")))?;
        if let Some(info) = devices.into_iter().find(|d| {
            d.vendor_id() == 0x34b7
                && d.product_id() == 0x2001
                && location(d.bus_id(), d.port_chain()) == port
                && d.product_string().is_none_or(|s| s == "hpm5e00evk")
        }) {
            match bulk(&info) {
                Ok(bot) => return Ok(Box::new(bot)),
                Err(err) => reason = err.to_string(),
            }
            // The system MSC driver may own the endpoints. Only switch transports
            // before issuing any SCSI command, never retry a partial update.
            #[cfg(windows)]
            if let Some(device) = super::windows::open(&info)? {
                return Ok(device);
            }
            #[cfg(target_os = "macos")]
            if let Some(device) = super::macos::open(&info)? {
                return Ok(device);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(unavailable(format!(
        "HPMBOOT on USB {port}: {reason}. Check USB access for 34b7:2001"
    )))
}

fn program(disk: &mut dyn Media, image: &[u8], port: &str) -> Result<(), Failure> {
    identify(disk, (image.len() / SECTOR) as u32)?;
    if !crate::output::capturing() {
        crate::outln!(
            "Writing {} UF2 sectors via {} on {port}",
            image.len() / SECTOR,
            disk.method()
        );
    }
    let mut buffer = [0; CHUNK];
    for (i, chunk) in image.chunks(CHUNK).enumerate() {
        let sector = i * CHUNK / SECTOR;
        let data = &mut buffer[..chunk.len()];
        data.copy_from_slice(chunk);
        disk.write_sectors(DATA_LBA + sector as u32, data)
            .map_err(|e| e.context(format!("UF2 sector {sector}")))?;
    }
    Ok(())
}

pub(super) fn write(port: &str, image: &[u8]) -> Result<Box<dyn Media>, Failure> {
    let mut disk = connect(port)?;
    program(disk.as_mut(), image, port)?;
    Ok(disk)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_byte_order_and_direction() {
        let packet = cbw(0x12345678, &rw10(0x2a, 0x11223344, 8), 4096);
        assert_eq!(&packet[..15], b"USBC\x78\x56\x34\x12\0\x10\0\0\0\0\x0a");
        assert_eq!(
            &packet[15..25],
            &[0x2a, 0, 0x11, 0x22, 0x33, 0x44, 0, 0, 8, 0]
        );
        assert_eq!(cbw(1, &rw10(0x28, 0, 1), 512)[12], 0x80);
    }
    #[test]
    fn rejects_failed_short_or_unrelated_status() {
        let status = *b"USBS\x01\0\0\0\0\0\0\0\0";
        assert!(check_csw(&status, 1).is_ok());
        assert!(check_csw(&status[..12], 1).is_err());
        for i in [0, 4, 8, 12] {
            let mut bad = status;
            bad[i] ^= 1;
            assert!(check_csw(&bad, 1).is_err());
        }
    }
    fn header() -> [u8; SECTOR] {
        let mut b = [0; 512];
        b[3..11].copy_from_slice(b"UF2 UF2 ");
        b[12] = 2;
        b[14] = 1;
        b[16] = 2;
        b[17] = 64;
        b[22..24].copy_from_slice(&258u16.to_le_bytes());
        b[43..50].copy_from_slice(b"HPMBOOT");
        b[54..62].copy_from_slice(b"FAT16   ");
        b[510..].copy_from_slice(&[0x55, 0xaa]);
        b
    }

    #[test]
    fn checks_volume_before_write() {
        let mut b = header();
        assert_eq!(info_sector(&b).unwrap(), 521);
        b[43] = 0;
        assert!(info_sector(&b).is_err());
    }

    #[derive(Default)]
    struct Mock {
        wrong_board: bool,
        fail_write: bool,
        writes: Vec<(u32, usize)>,
    }
    impl Scsi for Mock {
        fn command(&mut self, cdb: [u8; 10], data: &mut [u8]) -> Result<(), Failure> {
            let lba = u32::from_be_bytes(cdb[2..6].try_into().unwrap());
            match (cdb[0], lba) {
                (0x25, 0) => data.copy_from_slice(&[0, 1, 1, 8, 0, 0, 2, 0]),
                (0x28, 0) => data.copy_from_slice(&header()),
                (0x28, 521) => {
                    let info = b"TinyUF2 Bootloader 1.0\r\nBoard-ID: hpm5e00evk\r\n";
                    data[..info.len()].copy_from_slice(info);
                    if self.wrong_board {
                        data[info.len() - 3] = b'x';
                    }
                }
                (0x2a, _) => {
                    assert_eq!(data.len(), usize::from(cdb[8]) * SECTOR);
                    self.writes.push((lba, data.len()));
                    if self.fail_write {
                        return Err(unavailable("simulated write failure"));
                    }
                }
                _ => panic!("unexpected CDB {cdb:?}"),
            }
            Ok(())
        }
    }
    #[test]
    fn writes_only_validated_media_and_stops_on_error() {
        let image = [42; 9 * SECTOR];
        let mut disk = Mock {
            wrong_board: true,
            ..Default::default()
        };
        assert!(program(&mut disk, &image, "mock").is_err());
        assert!(disk.writes.is_empty());
        disk.wrong_board = false;
        disk.fail_write = true;
        assert!(program(&mut disk, &image, "mock").is_err());
        assert_eq!(disk.writes, [(8192, 4096)]);
        let mut disk = Mock::default();
        program(&mut disk, &image, "mock").unwrap();
        assert_eq!(disk.writes, [(8192, 4096), (8200, 512)]);
    }
}
