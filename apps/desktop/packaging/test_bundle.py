import struct
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bundle  # noqa: E402


class ConfigAndGeneratorTests(unittest.TestCase):
    def test_load_config_merges_gpui_configs_without_tauri_or_cabinsketch(self):
        stable = bundle.load_config("stable")
        self.assertEqual(stable["productName"], "Grail")
        self.assertEqual(stable["mainBinaryName"], "grail")
        self.assertEqual(stable["identifier"], "com.grail.stable")
        self.assertEqual(bundle.deep_link_schemes(stable), ["grail", "hyprnote"])
        self.assertNotIn(
            "CabinSketch-Regular.ttf", stable["bundle"]["resources"].values()
        )
        self.assertNotIn("CabinSketch-OFL.txt", stable["bundle"]["resources"].values())
        self.assertIn("icons/stable/icon.ico", stable["bundle"]["icon"])

    def test_render_nsis_script_closes_the_running_app_and_registers_url_schemes(self):
        config = bundle.load_config("stable")
        script = bundle.render_nsis_script(
            config,
            "2.1.0",
            Path("/stage"),
            Path("/out/Grail_2.1.0_x64-setup.exe"),
            Path("/icons/icon.ico"),
        )
        for expected in (
            'Name "Grail"',
            f'OutFile "{Path("/out/Grail_2.1.0_x64-setup.exe")}"',
            'taskkill /F /IM "grail.exe"',
            '"Grail is running. Select OK to close it and continue." /SD IDOK IDOK close_app',
            'WriteRegStr HKCU "Software\\Classes\\grail" "URL Protocol" ""',
            'WriteRegStr HKCU "Software\\Classes\\hyprnote" "URL Protocol" ""',
            'WriteUninstaller "$INSTDIR\\uninstall.exe"',
        ):
            self.assertIn(expected, script)

    def test_render_nsis_script_removes_tauri_uninstall_entry_left_by_upgrade(self):
        config = bundle.load_config("stable")
        with tempfile.TemporaryDirectory() as tmp:
            stage = Path(tmp)
            (stage / "CabinSketch-OFL.txt").write_text("still shipped")
            script = bundle.render_nsis_script(
                config, "2.1.0", stage, Path("/out/setup.exe"), None
            )
        install = script.split('Section "Uninstall"')[0]
        tauri_key = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Grail"
        gpui_key = (
            "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\com.grail.stable"
        )

        cleanup = install.index(f'ReadRegStr $R0 HKCU "{tauri_key}" "InstallLocation"')
        self.assertLess(
            install.index(f'WriteRegStr HKCU "{gpui_key}" "UninstallString"'), cleanup
        )
        self.assertIn("StrCmp $R0 '\"$INSTDIR\"' tauri_install_found", install)
        self.assertIn(
            'StrCmp $R0 "$INSTDIR" tauri_install_found tauri_install_done', install
        )
        self.assertIn(
            "  tauri_install_found:\n"
            f'    DeleteRegKey HKCU "{tauri_key}"\n'
            '    Delete "$INSTDIR\\CabinSketch-Regular.ttf"\n'
            "  tauri_install_done:",
            install,
        )

    def test_patch_bundle_type_marker_patches_once_and_preserves_prestamped_binary(
        self,
    ):
        with tempfile.TemporaryDirectory() as tmp:
            binary = Path(tmp) / "app"
            binary.write_bytes(b"prefix__TAURI_BUNDLE_TYPE_VAR_UNKsuffix")
            self.assertTrue(bundle.patch_bundle_type_marker(binary, "nsis"))
            patched = binary.read_bytes()
            self.assertEqual(patched, b"prefix__TAURI_BUNDLE_TYPE_VAR_NSSsuffix")
            self.assertFalse(bundle.patch_bundle_type_marker(binary, "nsis"))
            self.assertEqual(binary.read_bytes(), patched)

            missing = Path(tmp) / "missing"
            missing.write_bytes(b"no-marker-here")
            with self.assertRaises(SystemExit):
                bundle.patch_bundle_type_marker(missing, "nsis")

    def test_bundle_windows_refuses_a_console_program(self):
        with tempfile.TemporaryDirectory() as tmp:
            binary = Path(tmp) / "desktop-gpui.exe"
            header = bytearray(0x200)
            header[0:2] = b"MZ"
            header[0x3C:0x40] = struct.pack("<I", 0x80)
            header[0x80:0x84] = b"PE\0\0"
            header[0x80 + 92 : 0x80 + 94] = struct.pack("<H", 3)
            binary.write_bytes(bytes(header))
            args = SimpleNamespace(binary=binary, target="x86_64-pc-windows-msvc")
            with self.assertRaises(SystemExit):
                bundle.bundle_windows({}, args, Path(tmp), {"nsis"})


if __name__ == "__main__":
    unittest.main()
