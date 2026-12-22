"""Create a portable release from the locked Rust source and wasm-bindgen CLI."""
from pathlib import Path
import os
import re
import subprocess
import tempfile
import zipfile

worker = Path(__file__).resolve().parent
repo = worker.parent
output = repo / "out/Colophon-Connect-Alpha.zip"
output.parent.mkdir(exist_ok=True)
subprocess.run(["cargo", "build", "--locked", "--release", "--target", "wasm32-unknown-unknown"],
               cwd=worker, check=True)
wasm = worker / "target/wasm32-unknown-unknown/release/colophon_connect_worker.wasm"
with tempfile.TemporaryDirectory(dir=output.parent) as temp:
    build = Path(temp) / "build"
    subprocess.run([os.getenv("WASM_BINDGEN_BIN", "wasm-bindgen"), wasm, "--out-dir", build,
                    "--target", "web", "--out-name", "api", "--no-typescript"], check=True)
    (build / "index.js").write_text("""import { initSync, fetch } from './api.js'
import mod from './api_bg.wasm'
initSync({module: mod})
export default {fetch}
""")
    config = (worker / "wrangler.toml").read_text()
    config = re.sub(r"(?ms)^\[build\].*?(?=^\[\[d1_databases\]\])", "", config)
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("wrangler.toml", config)
        for path in build.rglob("*"):
            if path.is_file():
                archive.write(path, path.relative_to(temp))
        for name in ["LICENSE", "package.json", "package-lock.json", "LEEME.txt",
                     "prepare-config.mjs", "publicar.mjs", "Publicar.cmd"]:
            archive.write(worker / name, name)
        for path in (worker / "migrations").glob("*.sql"):
            archive.write(path, path.relative_to(worker))
        # Include corresponding source, never local state, configuration or backups.
        files = [repo / name for name in ("Cargo.toml", "rust-toolchain.toml", "LICENSE")]
        files.extend(worker / name for name in (
            "Cargo.lock", "wrangler.toml", "package-alpha.py", "LICENSE", "README.md",
            "package.json", "package-lock.json", "LEEME.txt", "prepare-config.mjs",
            "publicar.mjs", "Publicar.cmd"))
        files.extend((worker / "migrations").glob("*.sql"))
        for crate in (worker, repo / "crates/colophon-connect-core", repo / "crates/colophon-connect-api"):
            files.append(crate / "Cargo.toml")
            for ext in ("*.rs", "*.sql"):
                files.extend((crate / "src").rglob(ext))
        for path in files:
            archive.write(path, Path("fuente") / path.relative_to(repo))
print(output)
