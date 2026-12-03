"""Release installation regression: select matching Full assets without importing Jupyter."""
import importlib
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "jupyter"))
install = importlib.import_module("fitsviewer.install")


class FullWheelSelection(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        (self.root / "jupyter").mkdir()
        (self.root / "jupyter/pyproject.toml").write_text('[project]\nversion = "0.1.5rc1"\n')
        self.addCleanup(self.temporary.cleanup)

    def wheel(self, tag, directory="dist/full", version="0.1.5rc1"):
        path = self.root / directory / ("fitsviewer-" + version + "-py3-none-" + tag + ".whl")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"fixture")
        return path

    @patch.object(install.sys, "platform", "linux")
    @patch.object(install.platform, "machine", return_value="x86_64")
    def test_profile_directory_version_and_architecture(self, machine):
        expected = self.wheel("manylinux_2_28_x86_64")
        self.wheel("win_amd64")
        self.wheel("manylinux_2_28_aarch64")
        self.wheel("linux_x86_64", version="0.1.4rc2")
        self.assertEqual(install._source_wheel(self.root), expected)

    @patch.object(install.sys, "platform", "linux")
    @patch.object(install.platform, "machine", return_value="x86_64")
    def test_repaired_artifact_preferred_and_raw_excluded(self, machine):
        expected = self.wheel("manylinux_2_28_x86_64")
        self.wheel("linux_x86_64")
        self.wheel("linux_x86_64", directory="dist/full/raw")
        self.assertEqual(install._source_wheel(self.root), expected)

    @patch.object(install.sys, "platform", "win32")
    @patch.object(install.platform, "machine", return_value="AMD64")
    def test_windows_excludes_linux(self, machine):
        expected = self.wheel("win_amd64")
        self.wheel("manylinux_2_28_x86_64")
        self.assertEqual(install._source_wheel(self.root), expected)

    @patch.object(install.sys, "platform", "linux")
    @patch.object(install.platform, "machine", return_value="x86_64")
    def test_no_cross_profile_fallback(self, machine):
        self.wheel("linux_x86_64", directory="dist/mini")
        self.wheel("linux_x86_64", directory="dist/full/raw")
        with self.assertRaises(FileNotFoundError):
            install._source_wheel(self.root)

    @patch.object(install.sys, "platform", "linux")
    @patch.object(install.platform, "machine", return_value="x86_64")
    def test_explicit_legacy_directory(self, machine):
        expected = self.wheel("linux_x86_64", directory="dist")
        self.assertEqual(install._source_wheel(self.root), expected)


class WindowsDesktopStatus(unittest.TestCase):
    def setUp(self):
        self.desktop = importlib.import_module("fitsviewer.desktop")
        self.defaults = importlib.import_module("fitsviewer.defaults")
        platform = patch.object(self.desktop, "os", SimpleNamespace(name="nt"))
        platform.start()
        self.addCleanup(platform.stop)

    def test_build_without_desktop_keeps_all_status_fields(self):
        state = {"configured": {"default_viewer": True}}
        binding = {"enabled": True, "reasons": []}
        for profile in ("mini", "remote-pro"):
            with (
                self.subTest(profile=profile),
                patch("fitsviewer.build_info.build_info", return_value={"profile": profile, "desktop": False}),
                patch("fitsviewer.runtime.resources") as resources,
                patch.object(self.desktop.subprocess, "run") as native,
                patch("fitsviewer.management.snapshot", return_value=state),
                patch.object(install, "jupyter_binding", return_value=binding),
                patch.object(self.defaults, "load_settings", return_value=state["configured"]),
            ):
                status = self.desktop.details()
                self.assertEqual(status, {
                    "available": False,
                    "reason": "This FitsViewer build does not include the desktop module",
                    "registered": False,
                    "default": False,
                    "defaults": dict.fromkeys((".fits", ".fit", ".fts", ".fz")),
                    "default_requested": False,
                    "needs_windows_confirmation": False,
                    "progid": "FitsViewer.FITS",
                })
                self.assertEqual(install.installation_details(), {
                    "state": state, "binding": binding, "desktop": status,
                })
                self.assertEqual(self.defaults.status(), {"jupyter_default": True, "desktop": status})
                self.assertEqual(self.desktop.disable_default(), status)
                resources.assert_not_called()
                native.assert_not_called()

    def test_full_build_reads_native_status(self):
        binary = "fitsviewer-host.exe"
        status = {
            "registered": True,
            "default": True,
            "defaults": dict.fromkeys((".fits", ".fit", ".fts", ".fz"), "FitsViewer.FITS"),
            "default_requested": True,
            "needs_windows_confirmation": False,
            "progid": "FitsViewer.FITS",
        }
        with (
            patch("fitsviewer.build_info.build_info", return_value={"desktop": True}),
            patch("fitsviewer.runtime.resources", return_value=(None, binary, None)),
            patch.object(self.desktop.subprocess, "CREATE_NO_WINDOW", 0x08000000, create=True),
            patch.object(self.desktop.subprocess, "run", return_value=SimpleNamespace(stdout=json.dumps(status))) as native,
        ):
            self.assertEqual(self.desktop.details(), status)
        native.assert_called_once_with(
            [binary, "--desktop-default", "status"], check=True, capture_output=True,
            text=True, timeout=15, creationflags=0x08000000,
        )


class LinuxDesktopDefaults(unittest.TestCase):
    def setUp(self):
        self.desktop = importlib.import_module("fitsviewer.desktop")
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.config = self.root / "config"
        self.config.mkdir()
        environment = {"XDG_CONFIG_HOME": str(self.config), "XDG_DATA_HOME": str(self.root / "data")}
        system = SimpleNamespace(platform="linux", executable=str(self.root / "python"), prefix=sys.prefix)
        for name, value in (("os", SimpleNamespace(name="posix", environ=environment)), ("sys", system)):
            patcher = patch.object(self.desktop, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def test_disable_only_edits_default_sections_and_preserves_fallbacks(self):
        paths = self.desktop._paths()
        paths["state"].parent.mkdir(parents=True)
        paths["state"].write_text(json.dumps({"previous": {
            "image/fits": "previous.desktop",
            "application/fits": "old.desktop",
            "application/x-fits-gzip": None,
        }}), encoding="utf-8")
        other_sections = (
            b"[Added Associations]\r\n"
            b"image/fits=fitsviewer.desktop;third.desktop;\r\n"
            b"[Removed Associations]\r\n"
            b"application/fits=fitsviewer.desktop;other.desktop;\r\n"
        )
        config_mimeapps = self.config / "mimeapps.list"
        data_mimeapps = paths["desktop"].parent / "mimeapps.list"
        config_mimeapps.write_bytes(
            b"\xef\xbb\xbf# Keep CRLF and third-party entries\r\n"
            b"[Default Applications]\r\n"
            b"image/fits=unavailable.desktop;fitsviewer.desktop;backup.desktop; previous.desktop ;\r\n"
            b"application/fits=current.desktop;fitsviewer.desktop;extra.desktop;\r\n"
            b"application/x-fits-gzip=fitsviewer.desktop\r\n"
            b"text/plain=editor.desktop;\r\n" + other_sections
        )
        data_mimeapps.write_bytes(
            other_sections + b"[Default Applications]\n"
            b"image/fits=legacy.desktop;fitsviewer.desktop;\n"
            b"application/fits=fitsviewer.desktop;legacy.desktop;"
        )
        current = {"image/fits": self.desktop.IDENTIFIER, "application/fits": "current.desktop"}
        with (
            patch.object(self.desktop, "_default", side_effect=current.get),
            patch.object(self.desktop.subprocess, "run") as native,
        ):
            self.desktop.disable_default()
        native.assert_not_called()
        self.assertEqual(config_mimeapps.read_bytes(), (
            b"\xef\xbb\xbf# Keep CRLF and third-party entries\r\n"
            b"[Default Applications]\r\n"
            b"image/fits=unavailable.desktop; previous.desktop ;backup.desktop;\r\n"
            b"application/fits=current.desktop;extra.desktop;\r\n"
            b"text/plain=editor.desktop;\r\n" + other_sections
        ))
        self.assertEqual(data_mimeapps.read_bytes(), (
            other_sections + b"[Default Applications]\n"
            b"image/fits=legacy.desktop;\n"
            b"application/fits=legacy.desktop;"
        ))

    def test_install_no_default_registers_open_with_without_changing_defaults(self):
        mimeapps = self.config / "mimeapps.list"
        original = b"[Default Applications]\nimage/fits=fitsviewer.desktop;other.desktop;\n"
        mimeapps.write_bytes(original)
        (self.root / "fitsviewer").touch()
        web = self.root / "web"
        (web / "icons").mkdir(parents=True)
        (web / "icons/fitsviewer.svg").write_bytes(b"<svg/>")
        with (
            patch("fitsviewer.build_info.require_module"),
            patch("fitsviewer.runtime.resources", return_value=(None, None, web)),
            patch.object(self.desktop.shutil, "which", side_effect=lambda name: name),
            patch.object(self.desktop, "_default", return_value=self.desktop.IDENTIFIER),
            patch.object(self.desktop, "disable_default") as disable,
            patch.object(self.desktop.subprocess, "run") as native,
            patch("sys.stdout", new_callable=io.StringIO) as stdout,
        ):
            self.desktop.command(["install", "--no-default"])
        disable.assert_not_called()
        self.assertEqual([call.args[0][0] for call in native.call_args_list],
                         ["update-mime-database", "update-desktop-database"])
        self.assertTrue(json.loads(stdout.getvalue())["registered"])
        self.assertIn("MimeType=image/fits;", self.desktop._paths()["desktop"].read_text(encoding="utf-8"))
        self.assertEqual(mimeapps.read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
