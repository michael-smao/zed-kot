#!/usr/bin/env python3
"""SPEC-10: End-to-end packaged-app release-check harness for zed-kot.

Usage:
    .zed-kot/release-check/run.py [--app /path/to/zed-kot.app]

Runs all 8 acceptance checks from docs/specs/SPEC.md against the real packaged
macOS `zed-kot.app` bundle in isolated temp directories (never touching the
developer's real `$HOME`, `~/.zed-kot`, or `/Applications`).
"""

from __future__ import annotations

import argparse
import http.server
import importlib.util
import json
import os
import shutil
import signal
import socketserver
import stat
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUT = ROOT.parent / "zed-kot-darwin-arm64"


def run_cmd(cmd: list[str], *, cwd: Path = ROOT, env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
    proc = subprocess.run(cmd, cwd=str(cwd), env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        raise AssertionError(
            f"command failed ({proc.returncode}): {' '.join(cmd)}\n"
            f"--- stdout ---\n{proc.stdout[-2000:]}\n"
            f"--- stderr ---\n{proc.stderr[-2000:]}"
        )
    return proc


def check_crate_unit_suites() -> None:
    """Checks 2, 3, 4, 6, 7, 8 (pure domain & settings suites across all kot_* crates)."""
    run_cmd([
        "cargo",
        "test",
        "-p", "kot_team",
        "-p", "kot_intellij",
        "-p", "kot_change_review",
        "-p", "kot_completion",
        "-p", "kot_anydeck",
        "-p", "kot_worktrees",
        "-p", "kot_python",
        "-p", "kot_update",
        "-p", "settings",
        "--lib",
    ])


def check_bundle_integrity(app: Path) -> None:
    """Check 1a: macOS .app structure, Info.plist, codesign, Anydeck bundle."""
    assert app.is_dir(), f"packaged app not found: {app}"
    binary = app / "Contents/MacOS/zed-kot"
    plist = app / "Contents/Info.plist"
    anydeck_pkg = app / "Contents/Resources/zed-kot.anydeck-actionsource"
    meta_file = app / "Contents/Resources/kot-manifest.json"

    for required in (binary, plist, anydeck_pkg, meta_file):
        assert required.is_file(), f"missing required bundle artifact: {required}"

    bid = run_cmd(["plutil", "-extract", "CFBundleIdentifier", "raw", "-o", "-", str(plist)]).stdout.strip()
    assert bid == "com.zed-kot.app", f"unexpected CFBundleIdentifier: {bid}"

    run_cmd(["codesign", "--verify", "--deep", "--strict", str(app)])

    meta = json.loads(meta_file.read_text(encoding="utf-8"))
    assert meta.get("version"), "kot-manifest.json missing version"
    assert meta.get("commit"), "kot-manifest.json missing commit"


def check_live_packaged_app(app: Path) -> None:
    """Checks 1b, 5, 7: Zero cloud/telemetry, live Anydeck bridge RPC, post-RC zsh activation."""
    binary = app / "Contents/MacOS/zed-kot"
    spec = importlib.util.spec_from_file_location("anydeck_bridge", ROOT / ".zed-kot/anydeck/source/bridge.py")
    assert spec and spec.loader
    anydeck_bridge = importlib.util.module_from_spec(spec)
    sys.modules["anydeck_bridge"] = anydeck_bridge
    spec.loader.exec_module(anydeck_bridge)

    # Keep path short (< 104 bytes) for macOS Unix domain socket sun_path limit.
    tmp = Path(f"/tmp/zk-rc-{os.getpid()}")
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True)
    proc: subprocess.Popen | None = None
    try:
        fake_home = tmp / "h"
        user_data = tmp / "d"
        proj = tmp / "p"
        (fake_home / ".config").mkdir(parents=True)
        user_data.mkdir(parents=True)
        # Simulate pyenv overriding VIRTUAL_ENV inside ~/.zshrc
        (fake_home / ".zshrc").write_text('export VIRTUAL_ENV="/fake/pyenv/override"\n')

        venv = proj / ".venv"
        (venv / "bin").mkdir(parents=True)
        (venv / "pyvenv.cfg").write_text("home = /usr/bin\nversion = 3.12.4\n")
        (venv / "bin/python").write_text("#!/bin/sh\necho fake-python\n")
        os.chmod(venv / "bin/python", 0o755)
        (venv / "bin/activate").write_text(f'export VIRTUAL_ENV="{venv}"\nexport PATH="{venv}/bin:$PATH"\n')

        env = os.environ.copy()
        env["HOME"] = str(fake_home)
        env["ZDOTDIR"] = str(fake_home)
        env["ZED_KOT_DISABLE_UPDATE_CHECK"] = "1"

        stderr_log = tmp / "stderr.log"
        with open(stderr_log, "w") as err_f:
            proc = subprocess.Popen(
                [str(binary), "--user-data-dir", str(user_data), str(proj)],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=err_f,
            )

            # Wait for 0600 bridge socket
            bridge_dir = fake_home / ".zed-kot/bridge"
            sock_path = None
            for _ in range(60):
                if proc.poll() is not None:
                    break
                socks = list(bridge_dir.glob(f"{proc.pid}-*.sock")) if bridge_dir.exists() else []
                if socks:
                    sock_path = socks[0]
                    break
                time.sleep(0.2)

            assert proc.poll() is None and sock_path is not None, (
                f"packaged app failed to open bridge socket: {stderr_log.read_text()[-2000:]}"
            )
            mode = stat.S_IMODE(os.stat(sock_path).st_mode)
            assert mode == 0o600, f"expected 0600 bridge socket, got {oct(mode)}"

            # Allow any delayed startup tasks to settle, then assert ZERO external network sockets
            time.sleep(2.0)
            lsof = subprocess.run(
                ["lsof", "-a", "-p", str(proc.pid), "-i", "-n", "-P"],
                capture_output=True,
                text=True,
            )
            all_lines = [l for l in lsof.stdout.splitlines()[1:] if l.strip()]
            external = [l for l in all_lines if "127.0.0.1" not in l and "[::1]" not in l]
            assert len(external) == 0, "external network connections detected:\n" + "\n".join(external)

            # Verify telemetry log is empty
            telemetry_log = fake_home / "Library/Logs/zed-kot/telemetry.log"
            if telemetry_log.exists():
                assert telemetry_log.read_text().strip() == "", "telemetry.log is not empty"

            # Check 5: Live Anydeck Protocol v1 RPC round-trip
            anydeck_bridge.FOLDER = bridge_dir
            state = None
            for _ in range(30):
                state = anydeck_bridge.call(sock_path, "state")
                if state and state.get("folders"):
                    break
                time.sleep(0.2)

            assert state and state.get("protocol") == 1, f"invalid state: {state}"
            assert any(Path(f).resolve() == proj.resolve() for f in state["folders"]), f"folder missing: {state}"
            for key in ("review", "claude", "tabCompletion", "formatting"):
                assert key in state, f"state missing key {key}"

            recent = anydeck_bridge.call(sock_path, "recent")
            assert isinstance(recent, list) and len(recent) >= 1, f"invalid recent payload: {recent}"

            toggle_res = anydeck_bridge.call(sock_path, "run", {"action": "toggle-review"})
            assert toggle_res.get("ok") is True, f"toggle-review failed: {toggle_res}"

            # Check 7: Post-RC zsh activation beats pyenv override in ~/.zshrc
            hooks_dir = fake_home / ".zed-kot/shell-hooks"
            hook_zshrcs = []
            for _ in range(20):
                hook_zshrcs = list(hooks_dir.glob("wt-*/.zshrc")) if hooks_dir.exists() else []
                if hook_zshrcs:
                    break
                time.sleep(0.2)
            assert hook_zshrcs, f"no post-RC zsh hook generated under {hooks_dir}"

            zsh_env = env.copy()
            zsh_env["ZDOTDIR"] = str(hook_zshrcs[0].parent)
            zsh_out = run_cmd(["/bin/zsh", "-i", "-c", 'printf "VENV=%s" "$VIRTUAL_ENV"'], env=zsh_env).stdout
            assert f"VENV={venv}" in zsh_out or f"VENV={venv.resolve()}" in zsh_out, (
                f"post-RC zsh did not beat pyenv override: {zsh_out!r}"
            )

            # Clean shutdown + stale socket removal
            proc.send_signal(signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()

            assert len(anydeck_bridge.windows()) == 0
            assert not sock_path.exists()
    finally:
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.wait()
        shutil.rmtree(tmp, ignore_errors=True)


def check_signing_and_install_pipeline(out_dir: Path) -> None:
    """Check 8b: End-to-end sign-release.sh + install.sh against a local HTTP server."""
    zip_path = out_dir / "zed-kot-darwin-arm64.zip"
    manifest_path = out_dir / "latest.json"
    assert zip_path.is_file() and manifest_path.is_file(), f"missing archive/manifest in {out_dir}"

    tmp = Path(tempfile.mkdtemp(prefix="zed-kot-rc-install-"))
    server = None
    try:
        staged_out = tmp / "dist"
        staged_out.mkdir()
        shutil.copy2(zip_path, staged_out / zip_path.name)
        shutil.copy2(manifest_path, staged_out / manifest_path.name)

        key_path = tmp / "test-signing-key.pem"
        env = os.environ.copy()
        env["ZED_KOT_SIGNING_KEY"] = str(key_path)
        env["ZED_KOT_OUT_DIR"] = str(staged_out)
        env["ZED_KOT_ALLOW_UNEMBEDDED_KEY"] = "1"

        # 1. Generate ephemeral offline Ed25519 key & sign latest.json
        run_cmd([str(ROOT / ".zed-kot/sign-release.sh"), "--new-key"], env=env)
        assert stat.S_IMODE(os.stat(key_path).st_mode) == 0o600
        run_cmd([str(ROOT / ".zed-kot/sign-release.sh")], env=env)

        manifest = json.loads((staged_out / "latest.json").read_text(encoding="utf-8"))
        sig = manifest["assets"]["darwin-arm64"].get("signature")
        assert isinstance(sig, str) and len(sig) > 40, "missing signature after sign-release.sh"

        # 2. Serve latest.json + zip over localhost HTTP and verify install.sh installs cleanly
        class QuietHandler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(staged_out), **kwargs)

            def log_message(self, format, *args):
                pass

        server = socketserver.TCPServer(("127.0.0.1", 0), QuietHandler)
        port = server.server_address[1]
        manifest["assets"]["darwin-arm64"]["url"] = f"http://127.0.0.1:{port}/zed-kot-darwin-arm64.zip"
        (staged_out / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()

        install_dir = tmp / "Applications"
        install_env = os.environ.copy()
        install_env["ZED_KOT_INSTALL_DIR"] = str(install_dir)
        install_env["ZED_KOT_MANIFEST_URL"] = f"http://127.0.0.1:{port}/latest.json"
        install_env["ZED_KOT_NO_OPEN"] = "1"
        run_cmd([str(ROOT / ".zed-kot/install.sh")], env=install_env)

        installed_app = install_dir / "zed-kot.app"
        assert installed_app.is_dir(), "install.sh did not install zed-kot.app"
        run_cmd(["codesign", "--verify", "--deep", "--strict", str(installed_app)])
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="SPEC-10 zed-kot packaged-app release-check")
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT, help="Packaged output dir (contains zed-kot.app, zip, latest.json)")
    args = parser.parse_args()

    out_dir = args.out_dir.resolve()
    app = out_dir / "zed-kot.app"

    checks = [
        ("1. Crate & settings unit suites (SPEC-01..09)", lambda: check_crate_unit_suites()),
        ("2. Packaged macOS .app integrity & codesign (SPEC-09)", lambda: check_bundle_integrity(app)),
        ("3. Live packaged app: zero cloud/telemetry, Anydeck RPC, post-RC zsh (SPEC-01/05/07)", lambda: check_live_packaged_app(app)),
        ("4. Offline Ed25519 sign-release.sh + install.sh E2E (SPEC-09)", lambda: check_signing_and_install_pipeline(out_dir)),
    ]

    passed = 0
    for name, fn in checks:
        t0 = time.monotonic()
        print(f"[RUN ] {name}", flush=True)
        fn()
        dt = time.monotonic() - t0
        print(f"[PASS] {name} ({dt:.2f}s)", flush=True)
        passed += 1

    print(f"\nAll {passed}/{len(checks)} SPEC-10 release checks passed for {app}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
