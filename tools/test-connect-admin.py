"""Run with python3 tools/test-connect-admin.py. Uses an isolated SQLite fixture."""
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class AdminTests(unittest.TestCase):
    def test_account_lifecycle(self):
        with tempfile.TemporaryDirectory() as folder:
            db = Path(folder) / "connect.sqlite"
            backup = Path(folder) / "backup.sqlite"

            def run(*args):
                output = subprocess.check_output(
                    [sys.executable, ROOT / "tools/connect-admin.py", "--sqlite", db, *args]
                )
                return json.loads(output) if output else None

            with sqlite3.connect(db) as conn:
                conn.execute("PRAGMA foreign_keys=ON")
                for file in sorted((ROOT / "connect-worker/migrations").glob("*.sql")):
                    conn.executescript(file.read_text())
                conn.executemany(
                    "INSERT INTO users(username, display_name, salt, secret, created) VALUES (?, '', '', '', 0)",
                    [("ana",), ("leo",)],
                )
                conn.execute("INSERT INTO tokens VALUES ('test', 2, 0)")
                conn.execute("INSERT INTO reports VALUES (1, 1, 2, 'spam', 0)")
                conn.commit()
                self.assertEqual(run("reports")[0]["reported"], "leo")
                run("suspend", "leo")
                self.assertEqual(run("status")[0]["suspended"], 1)
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM tokens").fetchone()[0], 0)
                run("backup", backup)
                run("restore", "leo")
                self.assertEqual(run("status")[0]["suspended"], 0)
                conn.execute("DELETE FROM users WHERE username='leo'")
                conn.commit()
                self.assertEqual(run("reports"), [])
            with sqlite3.connect(backup) as saved:
                self.assertEqual(saved.execute("SELECT COUNT(*) FROM suspensions").fetchone()[0], 1)


if __name__ == "__main__":
    unittest.main()
