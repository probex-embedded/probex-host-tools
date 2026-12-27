# SPDX-License-Identifier: BSD-3-Clause
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from build_fpga_backend import build_macos_bundle


class MacBundleTests(unittest.TestCase):
    @patch("build_fpga_backend.subprocess.run")
    @patch("build_fpga_backend.subprocess.check_output", return_value="arm64")
    def test_icon_is_in_signed_bundle(self, _archs, run):
        icon = Path(__file__).resolve().parents[1] / "assets" / "probex.icns"
        self.assertEqual(icon.read_bytes()[:4], b"icns")
        for name in ("desktop", "spi", "fpga"):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                binary = root / name
                binary.write_bytes(b"application")
                helper = root / "helper"
                helper.write_bytes(b"helper")
                bundle = root / (name + ".app")

                def verify_icon(command, **kwargs):
                    if command[-1] == bundle:
                        contents = bundle / "Contents"
                        info = plistlib.loads((contents / "Info.plist").read_bytes())
                        installed = contents / "Resources" / info["CFBundleIconFile"]
                        self.assertEqual(installed.read_bytes(), icon.read_bytes())

                run.reset_mock()
                run.side_effect = verify_icon
                build_macos_bundle(root, bundle.name, name, "test." + name, binary, "1.0",
                                   helper if name == "fpga" else None)
                self.assertEqual(run.call_args.args[0][-1], bundle)
