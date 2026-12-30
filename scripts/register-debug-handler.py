#!/usr/bin/env python3
"""Register an already-built debug executable as the current user's Kindle link handler."""

import argparse
import os
from pathlib import Path
import subprocess

DESKTOP_ID = "io.github.gumbarros.SendToKindle.Debug.desktop"
LINK_TYPE = "x-scheme-handler/sendtokindle"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    repo = Path(__file__).resolve().parent.parent
    parser.add_argument("binary", type=Path, nargs="?", default=repo / "target/debug/send-to-kindle-cosmic")
    args = parser.parse_args()
    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error("build the debug executable first, or pass its path")
    if any(ord(character) < 32 or ord(character) == 127 for character in str(binary)):
        parser.error("the executable path contains a control character")

    data_home = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    desktop = data_home / "applications" / DESKTOP_ID
    desktop.parent.mkdir(parents=True, exist_ok=True)

    # Escape the Exec argument first, then the Desktop Entry string value.
    executable = "".join("\\" + char if char in '\\"$`' else char for char in str(binary))
    executable = executable.replace("\\", "\\\\").replace("%", "%%")
    desktop.write_text(
        "[Desktop Entry]\n"
        "Type=Application\n"
        "Name=Send to Kindle for COSMIC (Debug)\n"
        f'Exec="{executable}" %U\n'
        f"MimeType={LINK_TYPE};\n"
        "NoDisplay=true\n"
        "Terminal=false\n",
        encoding="utf-8",
    )
    subprocess.run(["xdg-mime", "default", DESKTOP_ID, LINK_TYPE], check=True)
    registered = subprocess.check_output(["xdg-mime", "query", "default", LINK_TYPE], text=True)
    if registered.strip() != DESKTOP_ID:
        raise SystemExit("The desktop did not select the debug handler. Check the default app for sendtokindle links.")
    print(f"Registered {binary} for sendtokindle links.")


if __name__ == "__main__":
    main()
