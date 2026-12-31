# SPDX-License-Identifier: BSD-3-Clause
"""Build or verify the bundled, freestanding Cortex-A9 OCM loader."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zlib

root = Path(__file__).resolve().parent
source_files = ('build.py', 'startup.S', 'loader.c', 'qspi.c', 'spi_nor.c',
                'loader.h', 'linker.ld')
prefix = os.environ.get('CROSS_COMPILE', 'arm-none-eabi-')
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--check', action='store_true')
parser.add_argument('--verify-source', action='store_true')
args = parser.parse_args()


def source_digest():
    digest = hashlib.sha256()
    for name in source_files:
        digest.update(name.encode() + b'\0')
        data = (root / name).read_bytes().replace(b'\r\n', b'\n')
        digest.update(data + b'\0')
    return digest.hexdigest()


if args.verify_source:
    manifest = root / 'manifest.json'
    image = root / 'loader.bin'
    if not manifest.is_file():
        raise SystemExit('Missing manifest.json')
    if not image.is_file():
        raise SystemExit('Missing loader.bin')
    data = image.read_bytes()
    meta = json.loads(manifest.read_text(encoding='utf-8'))
    if meta.get('source_sha256') != source_digest():
        raise SystemExit('Out of date: loader sources changed; rebuild loader.bin and manifest.json')
    if meta.get('size') != len(data) or meta.get('crc32') != zlib.crc32(data):
        raise SystemExit('Out of date: loader.bin does not match manifest.json')
    print('Zynq-7000 QSPI NOR Flashloader: source digest, size and CRC32 verified')
    raise SystemExit(0)

with tempfile.TemporaryDirectory() as tmp:
    elf = Path(tmp) / 'loader.elf'
    raw = Path(tmp) / 'loader.bin'
    subprocess.run([prefix+'gcc', '-mcpu=cortex-a9', '-marm', '-mfloat-abi=soft',
                    '-std=c11', '-Os', '-Wall', '-Wextra', '-Werror', '-ffreestanding',
                    '-fno-builtin', '-fno-stack-protector', '-nostdlib', '-Wl,--build-id=none',
                    '-Tlinker.ld', 'startup.S', 'loader.c', 'qspi.c', 'spi_nor.c', '-o', elf],
                   cwd=root, check=True)
    subprocess.run([prefix+'objcopy', '-O', 'binary', elf, raw], check=True)
    symbols = subprocess.check_output([prefix+'nm',elf],text=True).splitlines()
    layout = {name: int(addr,16) for addr,kind,name in map(str.split,symbols)
              if name in ('_start','_mailbox','_stack_top','_data_buffer','_sector_buffer')}
    data = raw.read_bytes()
    meta = dict(abi=1, size=len(data), crc32=zlib.crc32(data),
                source_sha256=source_digest(), layout=layout)
    for path, contents in [('loader.bin', data), ('manifest.json', (json.dumps(meta,indent=2,sort_keys=True)+'\n').encode())]:
        target = root/path
        if args.check:
            if target.read_bytes() != contents:
                raise SystemExit(f'Out of date: {path}')
        else:
            target.write_bytes(contents)
    print(f'Zynq-7000 QSPI NOR Flashloader: {len(data)} bytes, CRC32 {meta["crc32"]:08x}')
