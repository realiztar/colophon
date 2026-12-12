#!/usr/bin/env python3
"""Rebuilds the smoke test's screenshots and app log from a CI job log.

In CI, tools/android/smoke-test.sh prints them into the job's log, for readers
who cannot download the run's artifacts: the app log between BEGIN-APP-LOG and
END-APP-LOG, each screenshot in base64 between BEGIN-SCREENSHOT name and
END-SCREENSHOT name.

Usage: screenshots-from-log.py JOB_LOG OUT_DIR
"""

import base64
import pathlib
import re
import sys

# GitHub starts every line of a job's log with a timestamp.
TIMESTAMP = re.compile(r"^\d{4}-\d\d-\d\dT[\d:.]+Z ")


def write(out: pathlib.Path, block: str, lines: list[str]) -> pathlib.Path:
    if block == "colophon.txt":
        path = out / block
        path.write_text("\n".join(lines) + "\n")
    else:
        data = base64.b64decode("".join(line.strip() for line in lines))
        path = out / (block + (".jpg" if data[:2] == b"\xff\xd8" else ".png"))
        path.write_bytes(data)
    return path


def main() -> None:
    log, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    block, lines = None, []
    for raw in log.read_text(errors="replace").splitlines():
        # Parts of a long log start with a byte order mark.
        line = TIMESTAMP.sub("", raw.lstrip("\ufeff"))
        if line == "BEGIN-APP-LOG":
            block, lines = "colophon.txt", []
        elif line.startswith("BEGIN-SCREENSHOT "):
            block, lines = line.split(" ", 1)[1].strip(), []
        elif block and (line == "END-APP-LOG" or line.startswith("END-SCREENSHOT ")):
            print(write(out, block, lines))
            block = None
        elif block:
            lines.append(line)


if __name__ == "__main__":
    main()
