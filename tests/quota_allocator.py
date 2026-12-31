"""Linux root regression test: run in a private mount namespace (unshare -m)."""
import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile

spec = importlib.util.spec_from_file_location(
    "allocator", Path(__file__).resolve().parents[1] / "deploy/hosted-quota.py"
)
q = importlib.util.module_from_spec(spec)
spec.loader.exec_module(q)

with tempfile.TemporaryDirectory(prefix="hosted-quota-test-") as directory:
    q.ROOT = Path(directory) / "accounts"
    q.IMAGES = Path(directory) / "images"
    q.ROOT.mkdir()
    q.IMAGES.mkdir()
    q.SIZE = 64 * 1024**2
    q.RESERVE = 1024**2
    target = q.ROOT / "1"
    target.mkdir()
    image = q.IMAGES / "1.ext4"
    with image.open("xb") as file:
        file.truncate(q.SIZE)
    q.run("mkfs.ext4", "-q", "-m", "0", "-E",
          "nodiscard,lazy_itable_init=0,lazy_journal_init=0", image)
    q.run("mount", "-t", "ext4", "-o", "loop,nosuid,nodev,nodiscard", image, target)
    try:
        (target / "sentinel").write_bytes(b"existing world")
        assert image.stat().st_blocks * 512 < q.SIZE, "test requires sparse backing"
        v = os.statvfs(q.IMAGES)
        q.RESERVE = v.f_bavail * v.f_frsize + 1
        assert q.handle("status", "1") == "full", "insufficient disk must fail closed"
        q.RESERVE = 1024**2
        assert q.handle("status", "1") == "ready", "repair sparse backing on status"
        assert image.stat().st_blocks * 512 >= q.SIZE
        assert (target / "sentinel").read_bytes() == b"existing world"
        assert q.handle("status", "1") == "ready", "idempotent status"
    finally:
        subprocess.run(["umount", str(target)], check=True)
    assert q.handle("ensure", "2") == "ready", "new image provisions correctly"
    assert (q.IMAGES / "2.ext4").stat().st_blocks * 512 >= q.SIZE
    try:
        assert q.handle("status", "2") == "ready"
    finally:
        assert q.handle("release", "2") == "absent"
    assert not (q.IMAGES / "2.ext4").exists()
print("quota allocator regression passed")
