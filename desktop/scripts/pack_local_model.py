#!/usr/bin/env python3
"""Pack the pinned, offline Apple Silicon Qwen model into an AF Selector bundle."""
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
from urllib.request import Request, urlopen

TAG = "b12629"
ARCHIVE = f"llama-{TAG}-bin-macos-arm64.tar.gz"
RUNTIME_HASH = "c903f6d9d1449a49a0861731b3bb8f5c3ae1fbbd148290d2972690cd92452aed"
QWEN = "https://huggingface.co/Qwen/Qwen3-4B-Instruct-2507"
GGUF = "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF"
CACHE = Path(os.environ.get("AF_PICK_MODEL_CACHE", Path.home() / "Library/Caches/AF Selector/models"))


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as source:
        while block := source.read(1024 * 1024):
            h.update(block)
    return h.hexdigest()


def fetch(name, url, expected):
    target = CACHE / name
    if target.is_file() and digest(target) == expected:
        return target
    print(f"Downloading {name}", flush=True)
    with tempfile.NamedTemporaryFile(dir=CACHE, delete=False) as f:
        part = Path(f.name)
    try:
        with urlopen(Request(url, headers={"User-Agent": "AF-Selector-model-pack/1"}), timeout=90) as r, part.open("wb") as out:
            shutil.copyfileobj(r, out, 1024 * 1024)
        if digest(part) != expected:
            raise ValueError(f"SHA-256 verification failed for {name}")
        os.replace(part, target)
    finally:
        part.unlink(missing_ok=True)
    return target


def pack(out):
    if platform.machine() != "arm64" or sys.platform != "darwin":
        raise SystemExit("The built-in model pack targets Apple Silicon macOS. Use the compatible model service on other platforms.")
    CACHE.mkdir(parents=True, exist_ok=True)
    runtime = fetch(ARCHIVE, f"https://github.com/ggml-org/llama.cpp/releases/download/{TAG}/{ARCHIVE}", RUNTIME_HASH)
    weights = fetch("qwen3.gguf", GGUF + "/resolve/main/Qwen3-4B-Instruct-2507-Q4_K_M.gguf?download=true",
                    "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597")
    license_file = fetch("QWEN-LICENSE", QWEN + "/raw/main/LICENSE",
                         "832dd9e00a68dd83b3c3fb9f5588dad7dcf337a0db50f7d9483f310cd292e92e")
    out.mkdir(parents=True, exist_ok=True)
    libs = out / "runtime"
    libs.mkdir(exist_ok=True)
    with tarfile.open(runtime) as archive:
        for member in archive.getmembers():
            path = Path(member.name)
            if len(path.parts) != 2 or path.parts[0] != f"llama-{TAG}":
                continue
            name = path.name
            if name != "llama-completion" and name != "LICENSE" and not name.endswith(".dylib"):
                continue
            if name.endswith("-impl.dylib") and name != "libllama-completion-impl.dylib":
                continue
            dest = libs / name
            if member.issym() and Path(member.linkname).name == member.linkname:
                dest.unlink(missing_ok=True)
                dest.symlink_to(member.linkname)
            elif member.isfile():
                with archive.extractfile(member) as src, dest.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
                dest.chmod(0o755 if name != "LICENSE" else 0o644)
    if not (libs / "llama-completion").is_file():
        raise SystemExit("Missing inference executable in runtime package")
    shutil.copyfile(license_file, out / "QWEN-LICENSE")
    # Clone across APFS where possible. Replace atomically when updating an existing bundle.
    with tempfile.TemporaryDirectory(dir=out) as temp:
        new = Path(temp) / "qwen.gguf"
        if subprocess.run(["/bin/cp", "-c", str(weights), str(new)], stderr=subprocess.DEVNULL).returncode:
            shutil.copyfile(weights, new)
        new.chmod(0o644)
        os.replace(new, out / "qwen.gguf")


if __name__ == "__main__":
    pack(Path(sys.argv[1]))
