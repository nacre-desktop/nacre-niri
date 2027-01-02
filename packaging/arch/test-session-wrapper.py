#!/usr/bin/env python3
"""Exercise lamella-session with private HOME and mocked user services."""

import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent
WRAPPER = ROOT / "lamella-session"


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def run(active="", start_fails=False, reset_fails=False, with_nacre=False, no_config=False, overlay="", packaged=False):
    with tempfile.TemporaryDirectory(prefix="lamella-session-") as temp:
        root = Path(temp)
        home = root / "home"
        bindir = root / "bin"
        home.mkdir()
        bindir.mkdir()
        log = root / "calls"
        # A copy whose packaged-Nacre paths point into this folder: never the host's installed Nacre.
        nacre, marker = bindir / "nacre", root / "package.json.installed"
        text = WRAPPER.read_text()
        for real, fake in (("/usr/bin/nacre ]", f"{nacre} ]"), ("/usr/bin/nacre session", f"{nacre} session"),
                           ("/usr/share/nacre/package.json.installed", str(marker))):
            check(text.count(real) == 1, f"wrapper no longer names {real} once")
            text = text.replace(real, fake)
        wrapper = root / "lamella-session"
        wrapper.write_text(text)
        wrapper.chmod(0o755)
        if packaged:
            marker.write_text("{}\n")
            nacre.write_text("#!/bin/sh\nprintf 'nacre|%s\\n' \"$*\" >> \"$TEST_LOG\"\n")
            nacre.chmod(0o755)
        config = home / (
            ".local/share/nacre/niri-on-pc/session/config/config.kdl"
            if with_nacre
            else ".config/nacre/niri/config.kdl"
        )
        if not no_config:
            config.parent.mkdir(parents=True)
            config.write_text("# private test config\n")
            if with_nacre:
                (home / ".local/share/nacre/niri-on-pc/session/source-revision").write_text("test\n")
            if overlay:
                config = config.with_name(overlay)
                config.write_text('include "config.kdl"\n')
        systemctl = bindir / "systemctl"
        systemctl.write_text(
            "#!/bin/sh\n"
            "printf 'systemctl|%s|NIRI_CONFIG=%s\\n' \"$*\" \"${NIRI_CONFIG-}\" >> \"$TEST_LOG\"\n"
            "if [ \"$3\" = is-active ]; then\n"
            "  case \",${ACTIVE_UNITS-},\" in *\",$4,\"*) exit 0;; esac\n"
            "  exit 3\n"
            "fi\n"
            "if [ \"$*\" = '--user --wait start lamella.service' ] && [ \"${START_FAIL-0}\" = 1 ]; then exit 31; fi\n"
            # systemd 262 on a fresh install: the units exist on disk but were never loaded.
            "if [ \"$2\" = reset-failed ] && [ \"${RESET_FAIL-0}\" = 1 ]; then echo \"Unit $3 not loaded.\" >&2; exit 1; fi\n"
        )
        systemctl.chmod(0o755)
        dbus = bindir / "dbus-update-activation-environment"
        dbus.write_text(
            "#!/bin/sh\nprintf 'dbus|%s|NIRI_CONFIG=%s\\n' \"$*\" \"${NIRI_CONFIG-}\" >> \"$TEST_LOG\"\n"
        )
        dbus.chmod(0o755)
        if with_nacre:
            uwsm = bindir / "uwsm"
            uwsm.write_text(
                "#!/bin/sh\nprintf 'uwsm|%s|NIRI_CONFIG=%s|NACRE_COMPOSITOR=%s|WAIT=%s|FINALIZE=%s\\n' \"$*\" \"${NIRI_CONFIG-}\" \"${NACRE_COMPOSITOR-}\" \"${UWSM_WAIT_VARNAMES-}\" \"${UWSM_FINALIZE_VARNAMES-}\" >> \"$TEST_LOG\"\n"
            )
            uwsm.chmod(0o755)
            env_niri_config = str(config)
        else:
            env_niri_config = str(config)
        env = {
            **os.environ,
            "HOME": str(home),
            "PATH": str(bindir),
            "TEST_LOG": str(log),
            "ACTIVE_UNITS": active,
            "START_FAIL": "1" if start_fails else "0",
            "RESET_FAIL": "1" if reset_fails else "0",
            "NIRI_CONFIG": env_niri_config,
        }
        env.pop("MANAGERPID", None)
        env.pop("SYSTEMD_EXEC_PID", None)
        result = subprocess.run([str(wrapper)], env=env, check=False)
        calls = log.read_text().splitlines() if log.exists() else []
        return result.returncode, calls, env_niri_config


for unit in ("graphical-session.target", "niri.service", "lamella.service", "nacre-niri.service"):
    code, calls, _ = run(active=unit)
    check(code != 0, f"accepted active {unit}")
    check(not any("reset-failed" in call or "import-environment" in call for call in calls),
          f"mutated systemd before refusing active {unit}: {calls}")

code, calls, _ = run(no_config=True)
check(code != 0 and not any("reset-failed" in call or "import-environment" in call for call in calls),
      f"session without a Nacre config was not refused safely: {code}, {calls}")

code, calls, configured = run()
check(code == 0, f"normal start failed: {code}, {calls}")
check(any("reset-failed lamella.service lamella-shutdown.target" in call for call in calls),
      f"did not reset only renamed units: {calls}")
check(any("--wait start lamella.service" in call for call in calls),
      f"did not start renamed service: {calls}")
check(any("lamella-shutdown.target" in call for call in calls),
      f"did not stop through renamed target: {calls}")
check(any("unset-environment" in call and "NACRE_LAMELLA" in call and "NIRI_CONFIG" in call for call in calls),
      f"did not clean fork session variables from systemd: {calls}")
check(all(f"NIRI_CONFIG={configured}" in call
          for call in calls if "import-environment" in call or call.startswith("dbus|")),
      f"lost shared Nacre config in imported environment: {calls}")

code, calls, _ = run(start_fails=True)
check(code == 31, f"service failure status was hidden: {code}, {calls}")
check(any("start --job-mode=replace-irreversibly lamella-shutdown.target" in call for call in calls),
      f"did not clean up failed compositor session: {calls}")
code, calls, _ = run(reset_fails=True)
starts = [i for i, call in enumerate(calls) if "--wait start lamella.service" in call]
check(code == 0 and starts, f"unloaded units blocked the session without UWSM: {code}, {calls}")
check(any("--user daemon-reload" in call for call in calls[:starts[0]]),
      f"did not reload user units before starting without UWSM: {calls}")
code, calls, config = run(with_nacre=True)
uwsm_call = next((call for call in calls if call.startswith("uwsm|")), "")
check(code == 0 and f"uwsm|start -g -1 -e -D niri -- /usr/bin/lamella --session --config {config}" in uwsm_call,
      f"shared-config UWSM launch failed: {code}, {calls}")
check(f"NIRI_CONFIG={config}" in uwsm_call and "NACRE_COMPOSITOR=niri" in uwsm_call,
      f"lost Nacre session environment: {calls}")
check("NIRI_SOCKET" in uwsm_call and "NACRE_LAMELLA" in uwsm_call,
      f"UWSM did not manage Niri session variables: {calls}")
for prepared, overlay in ((False, "lamella.kdl"), (True, "lamella.kdl"), (True, "nacre-niri.kdl")):
    code, calls, config = run(with_nacre=prepared, overlay=overlay)
    check(code == 0 and config.endswith("/" + overlay),
          f"overlay startup failed: {code}, {calls}")
    check(any(f"NIRI_CONFIG={config}" in call for call in calls
              if "import-environment" in call or call.startswith("uwsm|")),
          f"fork overlay was not selected: {calls}")
# Packaged Nacre: `nacre session lamella` repairs the session files and puts the lock shim on PATH.
code, calls, _ = run(packaged=True)
check(code == 0 and calls == [c for c in calls if c.startswith("systemctl|--user -q is-active")] + ["nacre|session lamella"],
      f"packaged Nacre did not own the session start: {code}, {calls}")
code, calls, _ = run(active="niri.service", packaged=True)
check(code != 0 and not any(c.startswith("nacre|") for c in calls), f"packaged start skipped the active-session guard: {calls}")
print("PASS: packaged Nacre start, active-session guards, renamed units, config fallback and overlay preference, error cleanup, unloaded units without UWSM, UWSM config launch")
