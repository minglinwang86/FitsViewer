"""Install this complete distribution into a selected Python environment.

把当前完整安装包复制到指定环境，无需目标环境安装 Rust 或 Node.js。
"""
import argparse
import base64
import csv
import hashlib
import importlib.metadata
import io
import json
import os
import platform
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import zipfile
from .platform_support import python_at, script_at, shell_command


def _target_python(args):
    if args.python:
        value = os.path.expanduser(args.python)
        path = Path(shutil.which(value) or value).absolute()
    else:
        prefix = args.prefix
        if args.conda_env:
            conda = args.conda_exe or os.environ.get("CONDA_EXE") or shutil.which("conda")
            if not conda: raise ValueError("Conda not found; use --conda-exe or --prefix")
            if args.conda_env == "base":
                prefix = subprocess.check_output([conda, "info", "--base"], text=True).strip()
            else:
                envs = json.loads(subprocess.check_output([conda, "env", "list", "--json"], text=True))["envs"]
                matches = [p for p in envs if Path(p).name == args.conda_env]
                if len(matches) != 1: raise ValueError("Conda name is missing or ambiguous; use --prefix with its full path")
                prefix = matches[0]
        directory = Path(prefix).expanduser().absolute()
        path = python_at(directory)
    # Do not resolve this symlink: venv Python needs its original executable path.
    # 不解析 python 的软链接，否则可能误用基础环境。
    if not path.is_file(): raise FileNotFoundError("Target Python not found: " + str(path))
    return path


def _interactive_target(args, parser):
    if any([args.python, args.prefix, args.conda_env]): return
    if not sys.stdin.isatty(): parser.error("Select --python, --prefix or --conda-env; interactive selection needs a terminal")
    print("Installation target:\n  1. Current Python environment\n  2. A Python executable\n  3. A Conda environment")
    choice = input("Choose [1/2/3] (default 1): ").strip() or "1"
    if choice == "1": args.python = sys.executable
    elif choice == "2": args.python = input("Python executable path: ").strip()
    elif choice == "3": args.conda_env = input("Conda environment name (or base): ").strip()
    else: parser.error("Choose 1, 2 or 3")
    if not any([args.python, args.conda_env]): parser.error("Installation target cannot be empty")


def _choice(prompt, default):
    value = input(prompt + (" [Y/n]: " if default else " [y/N]: ")).strip().lower()
    if value in {"y", "yes"}: return "yes"
    if value in {"n", "no"}: return "no"
    if not value: return "yes" if default else "no"
    raise ValueError("Answer yes or no")


def _target_environment(python=None):
    # Inspect the selected environment, not this launcher's development overrides.
    # 检查目标环境，避免继承启动器的开发路径和端口配置。
    environment = {k: v for k, v in os.environ.items()
                   if not k.startswith("FITSVIEWER_") and k not in {"PYTHONPATH", "PYTHONHOME"}}
    source_config = str(Path(__file__).resolve().parents[2] / "jupyter/jupyter-config")
    paths = environment.get("JUPYTER_CONFIG_PATH", "").split(os.pathsep)
    paths = [p for p in paths if p and str(Path(p).resolve()) != source_config]
    if paths: environment["JUPYTER_CONFIG_PATH"] = os.pathsep.join(paths)
    else: environment.pop("JUPYTER_CONFIG_PATH", None)
    if os.name=='nt' and python:
        executable=Path(python)
        prefix=executable.parent.parent if executable.parent.name.lower()=='scripts' else executable.parent
        environment['PATH']=os.pathsep.join([str(prefix/p) for p in ['', 'Scripts', 'Library/bin']]+[environment.get('PATH','')])
    return environment


def _inspect(python):
    code = """import importlib.metadata as m,json,sys
def version(name):
    try:return m.version(name)
    except m.PackageNotFoundError:return None
print(json.dumps({'python':sys.executable,'prefix':sys.prefix,'python_version':list(sys.version_info[:3]),'jupyterlab':version('jupyterlab'),'fitsviewer':version('fitsviewer')}))
"""
    return json.loads(subprocess.check_output([str(python), "-c", code], text=True,
                                             env=_target_environment(python)))


def jupyter_binding():
    """Check effective configuration and importable server extensions."""
    from jupyter_core.paths import jupyter_config_path, jupyter_path
    from jupyter_server.extension.config import ExtensionConfigManager
    from jupyter_server.serverapp import ServerApp
    from jupyterlab.commands import get_app_dir, get_page_config
    from .server import require_proxy, validate_server_extension

    extensions = ExtensionConfigManager(read_config_path=jupyter_config_path()).get_jpserver_extensions()
    app = ServerApp()
    app.load_config_file(suppress_errors=False)
    extensions.update(app.jpserver_extensions)
    page = get_page_config(jupyter_path("labextensions"), str(Path(get_app_dir()) / "settings"))
    reasons = []
    for name in ["fitsviewer", "jupyter_server_proxy"]:
        if not extensions.get(name): reasons.append(name + " server extension is not enabled")
    for validate in [require_proxy, lambda: validate_server_extension("fitsviewer")]:
        try:
            validate()
        except RuntimeError as error:
            reasons.append(str(error))
    if not any(item["name"] == "fitsviewer" for item in page.get("federated_extensions", [])):
        reasons.append("FitsViewer JupyterLab extension is missing")
    for pattern in page.get("disabledExtensions", []):
        try: disabled = any(re.search(pattern, name) for name in ["fitsviewer", "fitsviewer:viewer"])
        except re.error: disabled = pattern in {"fitsviewer", "fitsviewer:viewer"}
        if disabled:
            reasons.append("FitsViewer JupyterLab extension is disabled")
            break
    return {"enabled": not reasons, "reasons": reasons}


def installation_details():
    """Read target ports, extension configuration and build-aware desktop status."""
    from .management import snapshot
    from .desktop import details
    return {"state": snapshot(), "binding": jupyter_binding(), "desktop": details()}


def _print_success(installed, details):
    state = details["state"]
    settings = state["configured"]
    port = settings["jupyter_port"] or "auto"
    browser = settings["browser_port"] or port
    print("\nFitsViewer installation successful (version " + installed["fitsviewer"] + ").")
    print("Installation environment:", installed["prefix"])
    print("Python executable:", installed["python"])
    print("JupyterLab port:", port, "(configured)")
    print("Browser access port:", browser, "(configured" + ("; same as JupyterLab)" if settings["browser_port"] is None else ")"))
    print("Standalone viewer port:", settings["viewer_port"] or "auto", "(configured)")
    print("JupyterLab viewer port:", settings["proxy_port"] or "auto", "(assigned when the viewer starts)")
    print("Running JupyterLab port:", state["jupyter"]["port"] if state["jupyter"] else "none detected in this environment")
    binding = details["binding"]
    print("JupyterLab binding:", "Yes (extensions enabled in configuration)" if binding["enabled"] else "No (" + "; ".join(binding["reasons"]) + ")")
    print("Default FITS viewer in JupyterLab:", "Yes" if settings.get("default_viewer", True) else "No (Open With remains available)")
    desktop = details.get("desktop", {})
    platform_name = "Windows" if os.name=='nt' else "Linux"
    print(platform_name + " desktop registration:", "Yes" if desktop.get("registered") else "No")
    is_default = desktop.get('default',False) if os.name=='nt' else desktop.get("defaults", {}).get("image/fits") == "fitsviewer.desktop"
    print(platform_name + " desktop default FITS viewer:", "Yes" if is_default else "No")
    if desktop.get('needs_windows_confirmation'): print('Confirm the default in Windows Settings > Apps > Default apps.')
    print("Bind or re-enable JupyterLab with:")
    python = [installed["python"], "-m", "jupyter"]
    for name in ["fitsviewer", "jupyter_server_proxy"]:
        print("  " + shell_command([*python, "server", "extension", "enable", "--py", name, "--sys-prefix"]))
    print("  " + shell_command([*python, "labextension", "enable", "fitsviewer", "fitsviewer:viewer", "--level=sys_prefix"]))
    print("Restart JupyterLab from this environment and refresh your browser to apply the binding.")
    print("Inspect ports:", shell_command([script_at(installed["prefix"],"fitsviewer"), "ports"]))


def _supported(info):
    value = info["jupyterlab"]
    if not value: return False
    numbers = value.split(".")
    return numbers[0] == "4" and int(numbers[1]) >= 4


def _source_wheel(source):
    """Find this release's Full wheel for the current host, excluding raw stages.

    从模块化构建目录选当前版本、当前平台的 Full 包，不混用 raw 或其他平台。
    """
    project = (source / "jupyter/pyproject.toml").read_text(encoding="utf-8")
    version = re.search(r'(?m)^version\s*=\s*"([^"]+)"', project).group(1)
    architecture = {"AMD64": "x86_64", "arm64": "aarch64"}.get(platform.machine(), platform.machine())
    def compatible(path):
        if sys.platform == "win32":
            return path.name.endswith("-win_amd64.whl") and architecture == "x86_64"
        return ("-linux_" in path.name or "-manylinux_" in path.name) and path.name.endswith("_" + architecture + ".whl")
    for folder in [source / "dist/full", source / "dist"]:
        candidates = [p for p in folder.glob("fitsviewer-" + version + "-*.whl") if compatible(p)]
        if candidates:
            return max(candidates, key=lambda p: ("-manylinux_" in p.name, p.stat().st_mtime_ns))
    raise FileNotFoundError("Build the Full wheel first, or specify --wheel")


def _wheel(directory, explicit):
    if explicit:
        path = Path(explicit).expanduser().absolute()
        if not path.is_file() or path.suffix != ".whl": raise ValueError("--wheel must point to a local wheel")
        return path
    source = Path(__file__).resolve().parents[2]
    if (source / "Cargo.toml").is_file():
        return _source_wheel(source)
    distribution = importlib.metadata.distribution("fitsviewer")
    package = Path(__file__).resolve().parent
    binary = "_vendor/bin/fitsviewer.exe" if os.name=='nt' else "_vendor/bin/fitsviewer"
    if not (package / binary).is_file(): raise ValueError("This installation does not contain the complete Rust runtime")
    wheel_info = distribution.read_text("WHEEL")
    tags = [line[5:] for line in wheel_info.splitlines() if line.startswith("Tag: ")]
    if not tags or not any(platform in tags[0] for platform in ['linux','win_amd64']): raise ValueError("Cannot reconstruct this platform's wheel")
    version = distribution.version
    name = "fitsviewer-" + version
    path = directory / (name + "-" + tags[0] + ".whl")
    records = []
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        def add(destination, data, mode=0o644):
            item = zipfile.ZipInfo(destination)
            item.compress_type = zipfile.ZIP_DEFLATED
            item.external_attr = (0o100000 | mode) << 16
            archive.writestr(item, data)
            digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
            records.append([destination, "sha256=" + digest, str(len(data))])
        for file in sorted(package.rglob("*")):
            if file.is_file() and not file.is_symlink() and "__pycache__" not in file.parts:
                add("fitsviewer/" + file.relative_to(package).as_posix(), file.read_bytes(), file.stat().st_mode & 0o777)
        for file in sorted((package / "labextension").rglob("*")):
            if file.is_file():
                add(name + ".data/data/share/jupyter/labextensions/fitsviewer/" + file.relative_to(package / "labextension").as_posix(), file.read_bytes())
        config = {"ServerApp": {"jpserver_extensions": {"fitsviewer": True}}}
        add(name + ".data/data/etc/jupyter/jupyter_server_config.d/fitsviewer.json", json.dumps(config).encode())
        for file in ["METADATA", "WHEEL", "entry_points.txt"]:
            text = distribution.read_text(file)
            if text is not None: add(name + ".dist-info/" + file, text.encode())
        for file in distribution.files or []:
            if ".dist-info/licenses/" in file.as_posix():
                suffix = file.as_posix().split(".dist-info/", 1)[1]
                add(name + ".dist-info/" + suffix, Path(distribution.locate_file(file)).read_bytes())
        record = name + ".dist-info/RECORD"
        output = io.StringIO(newline="")
        csv.writer(output, lineterminator="\n").writerows(records + [[record, "", ""]])
        archive.writestr(record, output.getvalue())
    return path


def install(arguments):
    from .build_info import build_info, require_module
    require_module("jupyter")
    parser = argparse.ArgumentParser(prog="fitsviewer install", description="Install FitsViewer into a selected JupyterLab Python environment")
    target = parser.add_mutually_exclusive_group()
    target.add_argument("--python", help="Target Python executable; venv symlinks are preserved")
    target.add_argument("--prefix", help="Conda/venv environment directory")
    target.add_argument("--conda-env", help="Existing Conda environment name, including base")
    parser.add_argument("--conda-exe", help="Path to conda when it is not on PATH")
    parser.add_argument("--wheel", help="Optional local wheel; otherwise use this installed distribution")
    parser.add_argument("--check", action="store_true", help="Inspect target only; do not install")
    parser.add_argument("--with-jupyter", action="store_true", help="Allow pip to install/upgrade JupyterLab 4.4+")
    parser.add_argument("--no-deps", action="store_true", help="Do not install dependencies (advanced)")
    parser.add_argument("--default-viewer", choices=["yes", "no"], help="Default FITS viewer in JupyterLab; preserve existing setting in noninteractive mode if omitted")
    parser.add_argument("--desktop-default", choices=["yes", "no"], help="Register native desktop as default, or restore previous desktop defaults")
    args = parser.parse_args(arguments)
    if args.desktop_default == "yes": require_module("desktop")
    _interactive_target(args, parser)
    python = _target_python(args)
    info = _inspect(python)
    if info["python_version"] < [3, 10, 0]: raise ValueError("Python 3.10+ is required")
    if args.check:
        info["supported_jupyterlab"] = _supported(info)
        print(json.dumps(info, indent=2))
        return 0 if info["supported_jupyterlab"] else 1
    if info['jupyterlab'] and int(info['jupyterlab'].split('.')[0]) >= 5:
        raise ValueError('JupyterLab 5.x is not supported yet. Select a separate JupyterLab 4 environment; no downgrade was performed.')
    if not _supported(info) and not args.with_jupyter:
        raise ValueError("Target needs JupyterLab 4.4+ (<5). Use --with-jupyter to install or upgrade it.")
    if sys.stdin.isatty():
        if args.default_viewer is None: args.default_viewer = _choice("Make FitsViewer the default FITS viewer in JupyterLab?", True)
        if args.desktop_default is None and build_info()["desktop"]:
            args.desktop_default = _choice("Make FitsViewer the default FITS viewer on this desktop?", False)
    with tempfile.TemporaryDirectory(prefix="fitsviewer-install-") as temporary:
        wheel = _wheel(Path(temporary), args.wheel)
        command = [str(python), "-m", "pip", "install", "--upgrade"]
        if args.no_deps: command.append("--no-deps")
        # This command binds Jupyter, so include its optional integration dependencies.
        # 此命令用于绑定 Jupyter；未授权升级时固定已有 Lab 版本，只补集成依赖。
        requirements = [str(wheel) + "[jupyter]"]
        if not args.with_jupyter and not args.no_deps:
            requirements.append("jupyterlab==" + info["jupyterlab"])
        subprocess.run([*command, *requirements], check=True, env=_target_environment(python))
    installed = _inspect(python)
    code = "import json; from fitsviewer.install import jupyter_binding; print(json.dumps(jupyter_binding()))"
    binding = json.loads(subprocess.check_output([str(python), "-c", code], text=True,
                                                env=_target_environment(python)))
    if not binding["enabled"]:
        raise ValueError("JupyterLab binding is unavailable. " + " ".join(binding["reasons"]))
    if args.default_viewer is not None:
        code = "from fitsviewer.settings import save_settings; save_settings({'default_viewer': " + str(args.default_viewer == "yes") + "})"
        subprocess.run([str(python), "-c", code], env=_target_environment(python), check=True)
    if args.desktop_default is not None:
        action = "install()" if args.desktop_default == "yes" else "disable_default()"
        subprocess.run([str(python), "-c", "from fitsviewer import desktop; desktop." + action], env=_target_environment(python), check=True)
    code = "import json; from fitsviewer.install import installation_details; print(json.dumps(installation_details()))"
    details = json.loads(subprocess.check_output([str(python), "-c", code], text=True,
                                                env=_target_environment(python)))
    _print_success(installed, details)
    return 0
