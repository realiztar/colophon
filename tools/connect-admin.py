#!/usr/bin/env python3
"""Operate a local Connect SQLite file or the colophon-connect D1 binding."""
import argparse
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import sys

WORKER = Path(__file__).resolve().parents[1] / "connect-worker"
WRANGLER = WORKER / "node_modules/.bin/wrangler"


def statement(action, name):
    if action in ("reports", "status"):
        if name:
            raise ValueError("This command takes no username")
        if action == "reports":
            return """SELECT r.id, datetime(r.created,'unixepoch') AS utc,
                      a.username AS reporter, b.username AS reported, r.reason,
                      s.user IS NOT NULL AS suspended
                      FROM reports r LEFT JOIN users a ON a.id=r.reporter
                      LEFT JOIN users b ON b.id=r.reported
                      LEFT JOIN suspensions s ON s.user=r.reported
                      ORDER BY r.id DESC LIMIT 100"""
        return """SELECT (SELECT COUNT(*) FROM users) AS accounts,
                  (SELECT COUNT(*) FROM reports) AS reports,
                  (SELECT COUNT(*) FROM suspensions) AS suspended"""
    # Wrangler takes SQL as text. Accept only the protocol's username alphabet.
    if not name or not re.fullmatch(r"[a-z0-9_.]{3,24}", name):
        raise ValueError("Expected a Connect username")
    user = f"SELECT id FROM users WHERE username='{name}'"
    if action == "suspend":
        return f"INSERT OR IGNORE INTO suspensions(user, created) SELECT id, unixepoch() FROM ({user}) RETURNING user"
    return f"DELETE FROM suspensions WHERE user IN ({user}) RETURNING user"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    db = parser.add_mutually_exclusive_group(required=True)
    db.add_argument("--sqlite", type=Path)
    db.add_argument("--d1", choices=["local", "remote"])
    parser.add_argument("action", choices=["status", "reports", "suspend", "restore", "backup"])
    parser.add_argument("argument", nargs="?", help="username or new backup file")
    args = parser.parse_args()
    backup = args.action == "backup"
    if backup:
        if not args.argument:
            parser.error("Specify a new backup file")
        path = Path(args.argument).resolve()
        if path.exists():
            parser.error("Backup destination already exists")
    else:
        sql = statement(args.action, args.argument)
    if args.sqlite:
        with sqlite3.connect(args.sqlite.resolve().as_uri() + "?mode=rw", uri=True) as conn:
            conn.row_factory = sqlite3.Row
            if backup:
                path.touch(mode=0o600, exist_ok=False)
                with sqlite3.connect(path) as copy:
                    conn.backup(copy)
                    if copy.execute("PRAGMA quick_check").fetchone()[0] != "ok":
                        raise ValueError("Invalid backup")
            else:
                print(json.dumps([dict(row) for row in conn.execute(sql)], indent=2))
    else:
        if not WRANGLER.exists():
            parser.error("Run npm ci in connect-worker first")
        command = ["export", "colophon-connect", "--output", str(path)] if backup else [
            "execute", "colophon-connect", "--json", "--command", sql]
        config = ["--config", "wrangler.remote.toml"] if args.d1 == "remote" else []
        subprocess.run([WRANGLER, "d1", *command, "--" + args.d1, *config], cwd=WORKER, check=True)


if __name__ == "__main__":
    import os
    os.umask(0o077)
    try:
        main()
    except (ValueError, OSError, sqlite3.Error, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
