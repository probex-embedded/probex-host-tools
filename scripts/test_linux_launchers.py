# SPDX-License-Identifier: BSD-3-Clause
"""Exercise the Linux staging and archive checks without building release binaries."""
from pathlib import Path
import tempfile
import unittest

from verify_package import DESKTOP, verify_linux_launchers
from build_all_in_one import stage_linux_launchers


class LinuxLauncherTests(unittest.TestCase):
    def test_stages_each_gui_with_its_own_desktop_id(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stage_linux_launchers(DESKTOP / "assets", root)
            verify_linux_launchers(root)
            launchers = root / "share/applications"
            self.assertEqual({p.stem for p in launchers.glob("*.desktop")}, {
                "probex-desktop", "probex-spi-programmer", "probex-fpga-programmer",
            })
            for path in launchers.glob("*.desktop"):
                entry = path.read_text(encoding="utf-8")
                self.assertIn("Name[zh_CN]=", entry)
                self.assertIn("Comment[zh_CN]=", entry)
            path = launchers / "probex-spi-programmer.desktop"
            entry = path.read_text(encoding="utf-8")
            path.write_text(entry.replace("Icon=probex-spi-programmer", "Icon=probex-insight"),
                            encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Icon"):
                verify_linux_launchers(root)


if __name__ == "__main__":
    unittest.main()
