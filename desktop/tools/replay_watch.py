#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-3-Clause
"""Replay the Pico 1 and Pico 2 firmware encoders against Desktop Direct Watch.

Run python3 tools/replay_watch.py /path/to/probex-firmware from desktop/.
Requires a trusted firmware checkout, a little-endian host and a native C compiler.
No probe, target SDK or firmware image is needed.
"""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

DESKTOP = Path(__file__).resolve().parents[1]

# Compile the production encoders in isolation from board and USB drivers.
PREAMBLE = r"""
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <stdio.h>
static void probex_store_le32(void *p, uint32_t x) { memcpy(p, &x, 4); }
static void probex_store_le16(void *p, uint16_t x) { memcpy(p, &x, 2); }
static unsigned interval, encoding, selection, lanes, period_code, groups_per_block;
static uint32_t crc_table[256];
enum {grid_adaptive=4, grid_raw=5, ARM_STREAM_SPARSE_RAW=6};
"""

HARNESS = r"""
static uint32_t value(unsigned mode, unsigned i)
{
    switch (mode) {
    case 0: return 0xfedcba98;
    case 1: return i * 10 + (i == 20 ? 40000 : 0);
    case 2: return i == 128 ? 127 : i;
    case 3: return i & 1 ? 0x7fffffff : 0x80000000;
    default: return i * 0x83de19bdU;
    }
}

int main(void)
{
    for (unsigned i = 0; i < 256; i++) {
        uint32_t c = i;
        for (unsigned j = 0; j < 8; j++)
            c = (c >> 1) ^ (0xedb88320U & (0U - (c & 1)));
        crc_table[i] = c;
    }
    for (unsigned m = 0; m < 10; m++) {
        char path[64];
        snprintf(path, sizeof path, "%s-watch-%u.bin", PORT, m);
        FILE *out = fopen(path, "wb");
        if (!out) return 1;
        unsigned hz = m == 6 ? 25000 : m == 5 ? 125000 : m >= 7 ? 100000 : 300000;
        unsigned block = m == 6 ? 64 : 256;
        unsigned count = hz / 4 / block * block;
        encoding = m >= 7 ? 3 : m == 6 ? 7 : m == 5 ? 5 : 4;
        lanes = m >= 6 ? 4 : 1;
        selection = m >= 7 ? 15 : 1;
        period_code = m >= 7 ? 10 : 0;
        groups_per_block = block;
        interval = (MHZ * 1000000 + hz / 2) / hz;
        for (unsigned k = 0; k < count; k += block) {
            block_t b[4] = {0};
            uint8_t dst[8180] = {0x10, 0};
            b[0].first = k;
            for (unsigned i = 0; i < block; i++) {
                unsigned correction = m <= 6 ? (i >= 40 ? 33 : 0) :
                                      (i % 2 ? (m == 8 ? 24 : m == 9 ? 222 : 0) : 0);
                uint32_t t = (mask - 1 + interval * (i + k) + correction) & mask;
                if (m == 6) {
                    b[0].sparse.ticks[i] = t;
                    for (unsigned j = 0; j < lanes; j++)
                        b[0].sparse.values[4*i+j] = (i+k)*4+j;
                } else {
                    b[0].records[i][0] = t;
                    for (unsigned j = 0; j < lanes; j++)
                        b[j].records[i][1] = m >= 7 ? (i+k)*4+j : value(m,i);
                }
            }
            uint32_t n = 2 + encode_block(dst + 2, b);
            if (fwrite(&n, 4, 1, out) != 1 || fwrite(dst, 1, n, out) != n) return 1;
        }
        if (fclose(out)) return 1;
    }
    return 0;
}
"""


def generate(firmware: Path, work: Path) -> None:
    for port, mhz in (("rp2040", 125), ("rp2350", 150)):
        source = (firmware / "firmware" / "ports" / port / "arm_stream.c").read_text()
        types = source[source.index("enum { batch"):source.index("} block_t;") + len("} block_t;")]
        encoder = source[source.index("static uint32_t stream_crc"):source.index("static probex_status_t take(")]
        (work / "encoder.c").write_text("\n".join((PREAMBLE, types, encoder, HARNESS)))
        exe = work / ("encoder.exe" if os.name == "nt" else "encoder")
        subprocess.run(
            [os.environ.get("CC", "cc"), "-O2", f'-DPORT="{port}"', f"-DMHZ={mhz}",
             "encoder.c", "-o", str(exe)], cwd=work, check=True,
        )
        subprocess.run([str(exe)], cwd=work, check=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    args = parser.parse_args()
    if sys.byteorder != "little":
        parser.error("the firmware encoder requires a little-endian host")
    with tempfile.TemporaryDirectory() as tmp:
        generate(args.firmware, Path(tmp))
        subprocess.run(
            ["cargo", "test", "--locked", "--bin", "probex-desktop",
             "capture::replay::firmware_corpus", "--", "--ignored", "--nocapture"],
            cwd=DESKTOP, env={**os.environ, "PROBEX_WATCH_CORPUS": tmp}, check=True,
        )


if __name__ == "__main__":
    main()
