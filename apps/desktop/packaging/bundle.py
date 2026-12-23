#!/usr/bin/env python3
"""Bundle a prebuilt GPUI binary as a Windows NSIS installer, and verify the result.

Reads GPUI-owned configs from `apps/desktop/packaging/config/desktop.conf*.json` and assets
from `apps/desktop/packaging/`. No `@tauri-apps/cli` build is invoked.

  APP_VERSION=1.5.0 cargo build --locked --release
  bundle.py bundle --channel staging --target x86_64-pc-windows-msvc \
      --binary target/release/desktop-gpui.exe --version 1.5.0
  bundle.py verify --channel staging --target x86_64-pc-windows-msvc \
      --version 1.5.0 <out>/x86_64-pc-windows-msvc/release/bundle
"""

import argparse
import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

PACKAGING = Path(__file__).resolve().parent
CONFIG_DIR = PACKAGING / "config"
REPO = PACKAGING.parents[2]

EXTERNAL_BIN = ["resources/cli/grail-cli"]

PE_SUBSYSTEM_WINDOWS_GUI = 2

TAURI_NSIS_LEFTOVER_FILES = ["CabinSketch-Regular.ttf", "CabinSketch-OFL.txt"]

VERIFIED_BUNDLES = ["nsis"]

BUNDLE_TYPE_PREFIX = b"__TAURI_BUNDLE_TYPE_VAR_"
BUNDLE_TYPE_CODES = {
    "nsis": b"NSS",
    "msi": b"MSI",
}


def check_target(target):
    if "-windows-" not in target:
        sys.exit(f"Unsupported target {target}")


def target_arch(target):
    return target.split("-")[0]


def requested_bundles(args):
    if not args.bundles:
        return set(VERIFIED_BUNDLES)
    kinds = {kind.strip() for kind in args.bundles.split(",") if kind.strip()}
    unknown = kinds - set(VERIFIED_BUNDLES)
    if not kinds or unknown:
        sys.exit(
            f"Can't verify --bundles {args.bundles} for {args.target}; choose from "
            + ",".join(VERIFIED_BUNDLES)
        )
    return kinds


def artifact(config, args, kind, suffix, checks):
    """The bundler names each package `<productName>_<version>_<arch><suffix>`; matching the
    product keeps another channel's package in the same folder from passing for this one."""
    pattern = f"{glob.escape(config['productName'])}_{args.version}_*{suffix}"
    return one(args.bundle_dir / kind, pattern, checks)


def merge(base, patch):
    """RFC 7396 merge patch."""
    if not isinstance(patch, dict):
        return patch
    result = dict(base) if isinstance(base, dict) else {}
    for key, value in patch.items():
        if value is None:
            result.pop(key, None)
        else:
            result[key] = merge(result.get(key), value)
    return result


def load_config(channel, config_dir=CONFIG_DIR):
    """The channel file merged over `desktop.conf.json`."""
    config = json.loads((config_dir / "desktop.conf.json").read_text())
    return merge(
        config, json.loads((config_dir / f"desktop.conf.{channel}.json").read_text())
    )


def deep_link_schemes(config):
    if isinstance(config.get("deepLink"), dict) and "schemes" in config["deepLink"]:
        return list(config["deepLink"]["schemes"])
    return list(
        config.get("plugins", {})
        .get("deep-link", {})
        .get("desktop", {})
        .get("schemes", [])
    )


def default_sidecar_dirs():
    return [PACKAGING]


def resolve_sidecar(sidecar, target, exe, search_dirs=None):
    dirs = list(default_sidecar_dirs() if search_dirs is None else search_dirs)
    name = Path(sidecar).name
    for directory in dirs:
        directory = Path(directory)
        for rel in (f"{sidecar}-{target}{exe}", f"{name}-{target}{exe}"):
            candidate = directory / rel
            if candidate.is_file():
                return candidate
    return None


def patch_bundle_type_marker(binary_path: Path, bundle_kind: str) -> bool:
    """Patches `__TAURI_BUNDLE_TYPE_VAR_UNK` in place on a staged copy of the binary.

    Leaves an already-stamped binary untouched so a pre-patched, Authenticode-signed Windows
    executable keeps its signature intact. Returns True if bytes were rewritten."""
    code = BUNDLE_TYPE_CODES[bundle_kind]
    target_marker = BUNDLE_TYPE_PREFIX + code
    unknown_marker = BUNDLE_TYPE_PREFIX + b"UNK"
    data = binary_path.read_bytes()
    if target_marker in data and unknown_marker not in data:
        return False
    count = data.count(unknown_marker)
    if count != 1:
        sys.exit(
            f"Expected 1 bundle-type marker ({unknown_marker.decode()}) in {binary_path}, found {count}"
        )
    mode = binary_path.stat().st_mode
    binary_path.write_bytes(data.replace(unknown_marker, target_marker, 1))
    binary_path.chmod(mode)
    return True


def pe_subsystem(binary_path: Path) -> int:
    """The `Subsystem` field of a PE image's optional header."""
    with Path(binary_path).open("rb") as file:
        header = file.read(4096)
    pe = int.from_bytes(header[0x3C:0x40], "little")
    if header[pe : pe + 4] != b"PE\0\0":
        sys.exit(f"{binary_path} is not a PE image")
    return int.from_bytes(header[pe + 92 : pe + 94], "little")


def copy_entry(src: Path, dst: Path):
    if src.is_dir():
        shutil.copytree(src, dst, symlinks=True, dirs_exist_ok=True)
    else:
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)


def nsis_escape(value: str) -> str:
    return value.replace("$", "$$").replace('"', '$\\"')


def render_nsis_script(
    config: dict,
    version: str,
    stage_dir: Path,
    output_exe: Path,
    icon_path: Path | None,
) -> str:
    product = config["productName"]
    exe = config["mainBinaryName"]
    identifier = config["identifier"]
    publisher = config["bundle"].get("publisher", "Fastrepl")
    schemes = deep_link_schemes(config)
    uninstall_key = (
        f"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{identifier}"
    )
    install_reg_key = f"Software\\{publisher}\\{product}"
    tauri_uninstall_key = (
        f"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{product}"
    )
    tauri_leftovers = [
        f'    Delete "$INSTDIR\\{nsis_escape(name)}"'
        for name in TAURI_NSIS_LEFTOVER_FILES
        if not (stage_dir / name).exists()
    ]

    icon_lines = []
    if icon_path is not None:
        icon_str = nsis_escape(str(icon_path))
        icon_lines.append(f'Icon "{icon_str}"')
        icon_lines.append(f'UninstallIcon "{icon_str}"')

    scheme_install = []
    scheme_uninstall = []
    for scheme in schemes:
        esc = nsis_escape(scheme)
        scheme_install.extend(
            [
                f'  WriteRegStr HKCU "Software\\Classes\\{esc}" "" "URL:{nsis_escape(product)}"',
                f'  WriteRegStr HKCU "Software\\Classes\\{esc}" "URL Protocol" ""',
                f'  WriteRegStr HKCU "Software\\Classes\\{esc}\\DefaultIcon" "" "$INSTDIR\\{nsis_escape(exe)}.exe,0"',
                f'  WriteRegStr HKCU "Software\\Classes\\{esc}\\shell\\open\\command" "" \'"$INSTDIR\\{nsis_escape(exe)}.exe" "%1"\'',
            ]
        )
        scheme_uninstall.append(f'  DeleteRegKey HKCU "Software\\Classes\\{esc}"')

    return "\n".join(
        [
            "Unicode True",
            "SetCompressor /SOLID lzma",
            f'Name "{nsis_escape(product)}"',
            f'OutFile "{nsis_escape(str(output_exe))}"',
            f'InstallDir "$LOCALAPPDATA\\{nsis_escape(product)}"',
            f'InstallDirRegKey HKCU "{nsis_escape(install_reg_key)}" ""',
            "RequestExecutionLevel user",
            *icon_lines,
            "",
            "Function .onInit",
            f'  nsExec::Exec \'"$SYSDIR\\cmd.exe" /c tasklist /FI "IMAGENAME eq {nsis_escape(exe)}.exe" /NH | "$SYSDIR\\find.exe" /I "{nsis_escape(exe)}.exe"\'',
            "  Pop $0",
            '  StrCmp $0 "0" 0 app_closed',
            f'  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "{nsis_escape(product)} is running. Select OK to close it and continue." /SD IDOK IDOK close_app',
            "  Abort",
            "  close_app:",
            f"    nsExec::ExecToLog 'taskkill /F /IM \"{nsis_escape(exe)}.exe\"'",
            "    Sleep 500",
            "  app_closed:",
            "FunctionEnd",
            "",
            'Section "Install"',
            '  SetOutPath "$INSTDIR"',
            f'  File /r "{nsis_escape(str(stage_dir))}\\*.*"',
            '  WriteUninstaller "$INSTDIR\\uninstall.exe"',
            f'  WriteRegStr HKCU "{nsis_escape(install_reg_key)}" "" "$INSTDIR"',
            f'  WriteRegStr HKCU "{nsis_escape(uninstall_key)}" "DisplayName" "{nsis_escape(product)}"',
            f'  WriteRegStr HKCU "{nsis_escape(uninstall_key)}" "DisplayVersion" "{nsis_escape(version)}"',
            f'  WriteRegStr HKCU "{nsis_escape(uninstall_key)}" "Publisher" "{nsis_escape(publisher)}"',
            f'  WriteRegStr HKCU "{nsis_escape(uninstall_key)}" "InstallLocation" "$INSTDIR"',
            f'  WriteRegStr HKCU "{nsis_escape(uninstall_key)}" "DisplayIcon" "$INSTDIR\\{nsis_escape(exe)}.exe,0"',
            f'  WriteRegStr HKCU "{nsis_escape(uninstall_key)}" "UninstallString" \'"$INSTDIR\\uninstall.exe"\'',
            f'  ReadRegStr $R0 HKCU "{nsis_escape(tauri_uninstall_key)}" "InstallLocation"',
            "  StrCmp $R0 '\"$INSTDIR\"' tauri_install_found",
            '  StrCmp $R0 "$INSTDIR" tauri_install_found tauri_install_done',
            "  tauri_install_found:",
            f'    DeleteRegKey HKCU "{nsis_escape(tauri_uninstall_key)}"',
            *tauri_leftovers,
            "  tauri_install_done:",
            f'  CreateShortCut "$SMPROGRAMS\\{nsis_escape(product)}.lnk" "$INSTDIR\\{nsis_escape(exe)}.exe"',
            *scheme_install,
            "SectionEnd",
            "",
            'Section "Uninstall"',
            f'  Delete "$SMPROGRAMS\\{nsis_escape(product)}.lnk"',
            *scheme_uninstall,
            f'  DeleteRegKey HKCU "{nsis_escape(uninstall_key)}"',
            f'  DeleteRegKey HKCU "{nsis_escape(install_reg_key)}"',
            '  RMDir /r "$INSTDIR"',
            "SectionEnd",
            "",
        ]
    )


def find_makensis(env=None) -> str:
    run_env = os.environ if env is None else env
    explicit = run_env.get("MAKENSIS")
    if explicit:
        return explicit
    found = shutil.which("makensis")
    if found:
        return found
    for candidate in (
        Path(r"C:\Program Files (x86)\NSIS\makensis.exe"),
        Path(r"C:\Program Files\NSIS\makensis.exe"),
    ):
        if candidate.is_file():
            return str(candidate)
    sys.exit("Could not find makensis; install NSIS or set MAKENSIS")


def bundle_windows(
    config,
    args,
    release: Path,
    bundles: set,
    *,
    packaging_dir=PACKAGING,
    sidecar_dirs=None,
    env=None,
):
    if "nsis" not in bundles:
        return
    if pe_subsystem(args.binary) != PE_SUBSYSTEM_WINDOWS_GUI:
        sys.exit(
            f"{args.binary} is a console program, so Windows would open a console window beside the app"
        )
    run_env = os.environ if env is None else env
    packaging_path = Path(packaging_dir)
    product = config["productName"]
    exe = config["mainBinaryName"]
    win_arch = {"x86_64": "x64", "aarch64": "arm64"}.get(
        target_arch(args.target), target_arch(args.target)
    )
    nsis_dir = release / "bundle" / "nsis"
    nsis_dir.mkdir(parents=True, exist_ok=True)
    for stale in nsis_dir.glob(f"{glob.escape(product)}_*-setup.exe*"):
        stale.unlink(missing_ok=True)
    output_exe = nsis_dir / f"{product}_{args.version}_{win_arch}-setup.exe"

    icon_path = None
    for icon_rel in config["bundle"].get("icon", []):
        if icon_rel.endswith(".ico"):
            candidate = (packaging_path / icon_rel).resolve()
            if candidate.is_file():
                icon_path = candidate
                break

    with tempfile.TemporaryDirectory(prefix="grail-nsis-") as tmp:
        tmp_path = Path(tmp)
        stage = tmp_path / "stage"
        stage.mkdir()

        staged_exe = stage / f"{exe}.exe"
        shutil.copy2(args.binary, staged_exe)
        patch_bundle_type_marker(staged_exe, "nsis")

        for sidecar in EXTERNAL_BIN:
            src = resolve_sidecar(
                sidecar, args.target, ".exe", search_dirs=sidecar_dirs
            )
            if src is None:
                sys.exit(
                    f"Missing sidecar {sidecar}-{args.target}.exe under "
                    + ", ".join(
                        str(d) for d in (sidecar_dirs or default_sidecar_dirs())
                    )
                )
            shutil.copy2(src, stage / f"{Path(sidecar).name}.exe")

        for src_rel, dest_rel in config["bundle"].get("resources", {}).items():
            src = (packaging_path / src_rel).resolve()
            if not src.exists():
                sys.exit(f"Missing resource {src}")
            copy_entry(src, stage / dest_rel)

        nsi = tmp_path / "installer.nsi"
        nsi.write_text(
            render_nsis_script(config, args.version, stage, output_exe, icon_path),
            encoding="utf-8",
        )
        makensis = find_makensis(env=run_env)
        subprocess.run([makensis, "/NOCD", str(nsi)], env=run_env, check=True)


def bundle(args):
    check_target(args.target)
    bundles = requested_bundles(args)
    config = load_config(args.channel)
    out = args.out.resolve()
    release = out / args.target / "release"
    release.mkdir(parents=True, exist_ok=True)
    bundle_windows(config, args, release, bundles)
    args.bundle_dir = release / "bundle"
    verify(args)


class Checks:
    def __init__(self):
        self.failures = []

    def expect(self, condition, message):
        if not condition:
            self.failures.append(message)

    def equal(self, actual, expected, what):
        self.expect(
            actual == expected, f"{what}: expected {expected!r}, got {actual!r}"
        )


def one(directory, pattern, checks):
    found = sorted(directory.glob(pattern))
    checks.expect(
        len(found) == 1, f"Expected one {pattern} in {directory}, found {found}"
    )
    return found[0] if found else None


def verify(args):
    check_target(args.target)
    config = load_config(args.channel)
    checks = Checks()
    if "nsis" in requested_bundles(args):
        artifact(config, args, "nsis", "-setup.exe", checks)
    if checks.failures:
        sys.exit("Bundle verification failed:\n- " + "\n- ".join(checks.failures))
    print(f"Verified {config['identifier']} {args.version} bundle for {args.target}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ["bundle", "verify"]:
        command = commands.add_parser(name)
        command.add_argument(
            "--channel", required=True, choices=["staging", "nightly", "stable"]
        )
        command.add_argument("--target", required=True)
        command.add_argument("--version", required=True)
        command.add_argument(
            "--bundles",
            help="Bundle types, e.g. nsis; verify checks only these "
            "(default: every type the platform builds)",
        )
    commands.choices["bundle"].add_argument("--binary", required=True, type=Path)
    commands.choices["bundle"].add_argument(
        "--out", type=Path, default=REPO / "apps/desktop/target/packaging.noindex"
    )
    commands.choices["verify"].add_argument("bundle_dir", type=Path)
    args = parser.parse_args()
    {"bundle": bundle, "verify": verify}[args.command](args)


if __name__ == "__main__":
    main()
