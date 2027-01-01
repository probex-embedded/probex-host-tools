# SPDX-License-Identifier: BSD-3-Clause
"""Execute the bundled ARM image against a memory-only NOR: uv run --with unicorn test_loader.py"""
from pathlib import Path
import struct
import unittest
import zlib

from unicorn import Uc, UC_ARCH_ARM, UC_MODE_ARM, UC_HOOK_MEM_WRITE, UC_HOOK_MEM_READ
from unicorn.arm_const import UC_CPU_ARM_CORTEX_A9, UC_ARM_REG_R0, UC_ARM_REG_PC

CODE = Path(__file__).with_name('loader.bin').read_bytes()
MAIL, DATA, QSPI = 0xc000, 0x10000, 0xe000d000
PING, IDENTIFY, READ, VERIFY, PROGRAM, ERASE, STOP = range(7)
MODIFIED = 1 << 8
ID = 0x166085


def word(n):
    return struct.pack('<I', n)


class Board:
    def __init__(self, mode):
        self.nor = bytearray(b'\xa5' * 0x400000)
        self.commands = []
        self.sr = self.seq = 0
        self.tx, self.rx = bytearray(), bytearray()
        self.drop_program = False
        self.reject_erase = False
        self.false_blank_bytes = 0
        self.mask_erase_residue = False
        self.wren_ignore_after_erase = False
        self.fail_fifo_after_program = False
        self.post_program_status = ()
        self.status_samples = iter(())
        self.stuck_wel = False
        self.fifo_fault = None
        cpu = self.cpu = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_A9)
        cpu.mem_map(0x4000, 0x8000)
        cpu.mem_map(MAIL, 4096)
        cpu.mem_map(0xf000, 0x21000)  # stack and both buffers
        cpu.mem_map(QSPI, 4096)
        cpu.mem_write(0x4000, CODE)
        cpu.reg_write(UC_ARM_REG_R0, mode)
        cpu.hook_add(UC_HOOK_MEM_WRITE, self.write, begin=QSPI, end=QSPI + 0xff)
        cpu.hook_add(UC_HOOK_MEM_READ, self.read, begin=QSPI, end=QSPI + 0xff)
        cpu.hook_add(UC_HOOK_MEM_WRITE, self.done, begin=MAIL + 4, end=MAIL + 7)
        cpu.emu_start(0x4000, 0, count=100)
        assert cpu.mem_read(MAIL + 12, 4) == word(0x5a514301)

    def done(self, cpu, access, addr, size, value, data):
        # A write hook suspends the CPU at the store itself. On resumption the
        # old completion is stored once more before the next request is read.
        if value == self.seq:
            cpu.emu_stop()

    def read(self, cpu, access, addr, size, value, data):
        if addr == QSPI + 4:
            value = self.fifo_fault if self.fifo_fault is not None else (0x14 if self.rx else 4)
            cpu.mem_write(addr, word(value))
        elif addr == QSPI + 0x20:
            assert self.rx
            cpu.mem_write(addr, bytes(self.rx[:4]).rjust(4, b'\0'))
            del self.rx[:4]

    def write(self, cpu, access, addr, size, value, data):
        reg = addr - QSPI
        if reg in (0x80, 0x84, 0x1c):
            self.tx.extend(word(value)[:{0x80: 1, 0x84: 2, 0x1c: 4}[reg]])
        if reg != 0 or not value & 0x10000:
            return
        assert not self.rx and 0 < len(self.tx) <= 252
        assert word((len(self.tx) + 3) // 4) == cpu.mem_read(QSPI + 0x2c, 4)
        op, off = self.tx[0], int.from_bytes(self.tx[1:4], 'big')
        self.commands.append(op)
        self.rx = bytearray(len(self.tx))
        if op == 0x9f:
            self.rx[1:] = word(ID)[:3]
        elif op == 0x5a:
            self.rx[5:9] = b'SFDP'
        elif op == 5:
            self.sr = next(self.status_samples, self.sr)
            self.rx[1] = self.sr
        elif op == 6:
            if not (self.wren_ignore_after_erase and 0x20 in self.commands):
                self.sr |= 2
        elif op == 4:
            assert self.sr == 2 and len(self.tx) == 1
            if not self.stuck_wel:
                self.sr = 0
        elif op == 3:
            if self.fail_fifo_after_program and 2 in self.commands:
                self.fifo_fault = 0x41
            n = len(self.tx) - 4
            if self.false_blank_bytes:
                self.rx[4:] = b'\xff' * n
                self.false_blank_bytes -= n
            else:
                self.rx[4:] = self.nor[off:off+n]
        elif op in (0x20, 0x52, 0xd8):
            n = {0x20: 4096, 0x52: 32768, 0xd8: 65536}[op]
            assert self.sr == 2 and off % n == 0
            if not self.reject_erase:
                self.nor[off:off+n] = b'\xff' * n
                if self.mask_erase_residue:
                    self.nor[off] = 0xa5
                    self.false_blank_bytes = 128
                self.sr = 0
        elif op == 2:
            assert self.sr == 2 and off % 256 + len(self.tx) - 4 <= 256
            self.status_samples = iter(self.post_program_status)
            if not self.drop_program:
                for i, byte in enumerate(self.tx[4:]):
                    self.nor[off+i] &= byte
            self.sr = 0
        else:
            raise AssertionError(f'Unexpected SPI command {op:#x}')
        self.tx.clear()

    def request(self, op, address=0, size=0, payload=b'', *, erase=0x20, sector=4096,
                page=256, bad_crc=False, bad_command=False, skip=False, jedec=ID):
        cpu = self.cpu
        if payload:
            cpu.mem_write(DATA, payload)
            size = len(payload)
        self.seq += 2 if skip else 1
        args = struct.pack('<9I', op, address, size, jedec, len(self.nor), sector, page,
                           erase, zlib.crc32(payload) ^ bad_crc)
        cpu.mem_write(MAIL + 16, args + word(zlib.crc32(args) ^ self.seq ^ bad_command))
        cpu.mem_write(MAIL, word(self.seq))
        cpu.emu_start(cpu.reg_read(UC_ARM_REG_PC), 0, count=30000000)
        assert cpu.mem_read(MAIL + 4, 4) == word(self.seq)
        self.detail = int.from_bytes(cpu.mem_read(MAIL + 56, 4), 'little')
        raw = int.from_bytes(cpu.mem_read(MAIL + 8, 4), 'little')
        self.modified = bool(raw & MODIFIED)
        return raw & 0xff


class LoaderTests(unittest.TestCase):
    def test_readback_rejects_transient_blank_burst(self):
        for address, length in [(0, 4096), (7, 37)]:
            with self.subTest(address=address):
                b = Board(READ)
                b.false_blank_bytes = 128
                self.assertEqual(b.request(READ, address, length), 9)
                self.assertFalse(b.modified)
                self.assertNotIn(6, b.commands)

    def test_final_compare_rechecks_apparent_blank_after_erase(self):
        for op in (ERASE, PROGRAM):
            with self.subTest(op=op):
                b = Board(op)
                b.mask_erase_residue = True
                payload = b'\xff' * 4096 if op == PROGRAM else b''
                self.assertEqual(b.request(op, 4096, 4096, payload), 7)
                self.assertEqual(b.detail, 4096)
                self.assertTrue(b.modified)
                self.assertEqual(b.commands.count(0x20), 1)

    def test_blank_erase_requires_two_matching_reads(self):
        for size, opcode in [(4096, 0x20), (32768, 0x52), (65536, 0xd8)]:
            for false_blank in [False, True]:
                with self.subTest(size=size, false_blank=false_blank):
                    b = Board(ERASE)
                    if false_blank:
                        b.false_blank_bytes = size
                        b.nor[0:size-1] = b'\xff' * (size-1)
                    else:
                        b.nor[:size] = b'\xff' * size
                    before = b.nor.copy()
                    rc = b.request(ERASE, 0, size, sector=size, erase=opcode)
                    self.assertEqual(rc, 9 if false_blank else 0)
                    self.assertEqual(b.commands.count(3), 2 * size // 128)
                    self.assertNotIn(6, b.commands)
                    self.assertNotIn(opcode, b.commands)
                    self.assertEqual(b.nor, before)

    def test_transient_idle_wel_does_not_abort_or_replay_program(self):
        payload = bytes(range(256)) * 16
        for samples in [(3, 3, 2, 0), (2, 3, 3, 2, 0), (2,) * 7 + (3, 2, 0)]:
            with self.subTest(samples=samples):
                b = Board(PROGRAM)
                b.post_program_status = samples
                self.assertEqual(b.request(PROGRAM, 0x34b000, payload=payload), 0)
                self.assertEqual(b.nor[0x34b000:0x34c000], payload)
                self.assertEqual(b.commands.count(2), 32)
                self.assertEqual(b.commands.count(0x20), 1)
                self.assertNotIn(4, b.commands)

    def test_rejected_program_stops_without_replay(self):
        b = Board(PROGRAM)
        b.drop_program = True
        b.post_program_status = (2,)
        self.assertEqual(b.request(PROGRAM, payload=b'X' * 256), 6)
        self.assertEqual(b.commands.count(2), 1)
        self.assertEqual(b.commands[-10:], [5] * 8 + [4, 5])
        self.assertEqual(b.sr, 0)

    def test_rejected_erase_disarms_and_checks_wel(self):
        for stuck, code in [(False, 6), (True, 10)]:
            b = Board(ERASE)
            b.reject_erase = True
            b.stuck_wel = stuck
            self.assertEqual(b.request(ERASE, 0, 4096), code)
            self.assertEqual(b.commands[-3:], [5, 4, 5])
            self.assertEqual(b.commands.count(0x20), 1)
            self.assertEqual(b.sr, 2 if stuck else 0)

    def test_fifo_error_and_timeout_release_chip_select(self):
        for fault, result in [(0x41, 3), (0, 2)]:
            board = Board(IDENTIFY)
            board.fifo_fault = fault
            self.assertEqual(board.request(IDENTIFY, 0x9f, 4), result)
            self.assertTrue(int.from_bytes(board.cpu.mem_read(QSPI, 4), 'little') & (1 << 10))
            self.assertEqual(board.commands, [0x9f])

    def test_detect_cannot_touch_array(self):
        b = Board(IDENTIFY)
        self.assertEqual(b.request(PING), 0)
        self.assertEqual(b.detail, 0x5a514301)
        self.assertEqual(b.request(IDENTIFY, 0x9f, 4), 0)
        self.assertEqual(b.cpu.mem_read(DATA, 4), word(ID << 8))
        self.assertEqual(b.request(IDENTIFY, 0x5a, 12), 0)
        self.assertEqual(b.cpu.mem_read(DATA + 5, 4), b'SFDP')
        self.assertEqual(b.request(ERASE, 0, 4096), 1)
        self.assertEqual(b.commands, [0x9f, 0x5a])

    def test_program_and_verify_recheck_matching_reads(self):
        for op in (PROGRAM, VERIFY):
            for length in (4096, 37):
                with self.subTest(op=op, length=length):
                    b = Board(op)
                    b.false_blank_bytes = 4096
                    self.assertEqual(b.request(op, 0, payload=b'\xff' * length), 9)
                    self.assertFalse(b.modified)
                    self.assertNotIn(6, b.commands)
                    self.assertNotIn(0x20, b.commands)
                    self.assertEqual(b.nor[:4096], b'\xa5' * 4096)

    def test_failure_after_erase_reports_modified_sector(self):
        b = Board(PROGRAM)
        b.wren_ignore_after_erase = True
        self.assertEqual(b.request(PROGRAM, 0, payload=b'X' * 16), 5)
        self.assertTrue(b.modified)
        self.assertEqual(b.nor[:4096], b'\xff' * 4096)
        self.assertEqual(b.commands.count(0x20), 1)
        self.assertNotIn(2, b.commands)

    def test_final_verify_transfer_failure_reports_modified_sector(self):
        b = Board(PROGRAM)
        b.fail_fifo_after_program = True
        self.assertEqual(b.request(PROGRAM, 0, payload=b'X' * 16), 3)
        self.assertTrue(b.modified)
        self.assertEqual(b.nor[:16], b'X' * 16)

    def test_preserve_skip_and_verify(self):
        b = Board(PROGRAM)
        data = bytes(range(251)) * 3
        expected = b.nor.copy()
        expected[4301:4301+len(data)] = data
        self.assertEqual(b.request(PROGRAM, 4301, payload=data), 0)
        self.assertEqual(b.nor, expected)
        self.assertEqual(b.request(PROGRAM, 4301, payload=data), 0)
        self.assertEqual(b.commands.count(0x20), 1)
        self.assertEqual(b.request(STOP), 0)
        v = Board(VERIFY)
        v.nor = b.nor
        self.assertEqual(v.request(VERIFY, 4301, payload=data), 0)
        self.assertEqual(v.request(VERIFY, 4301, payload=b'\xff'), 7)
        self.assertEqual(v.detail, 4301)
        self.assertNotIn(6, v.commands)
        r = Board(READ)
        r.nor = b.nor
        self.assertEqual(r.request(READ, 4301, len(data)), 0)
        self.assertEqual(r.detail, zlib.crc32(data))
        self.assertEqual(r.cpu.mem_read(DATA, len(data)), data)

    def test_erase_and_failures(self):
        for size, op in [(4096, 0x20), (32768, 0x52), (65536, 0xd8)]:
            b = Board(ERASE)
            self.assertEqual(b.request(ERASE, size, size, sector=size, erase=op), 0)
            self.assertEqual(b.nor[size-1:2*size+1], b'\xa5' + b'\xff' * size + b'\xa5')
        for opts in [dict(erase=0xc7), dict(page=0), dict(bad_crc=True), dict(jedec=0),
                     dict(bad_command=True), dict(skip=True), dict(address=4095)]:
            b = Board(PROGRAM)
            self.assertNotEqual(b.request(PROGRAM, payload=b'test', **opts), 0)
            self.assertNotIn(6, b.commands)
        b = Board(PROGRAM)
        b.drop_program = True
        self.assertEqual(b.request(PROGRAM, payload=b'test'), 7)
        b = Board(PROGRAM)
        b.sr = 4
        self.assertEqual(b.request(PROGRAM, payload=b'test'), 5)
        self.assertNotIn(6, b.commands)


if __name__ == '__main__':
    unittest.main()
