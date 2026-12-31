"""Serialized local provisioning. Only accepts an operation and numeric owner ID."""
import os
import re
import socketserver
import subprocess
from pathlib import Path

ROOT = Path('/srv/hosted-accounts')
IMAGES = Path('/var/lib/hosted-quota')
SIZE = 5_000_000_000 // 4096 * 4096
RESERVE = 2 * 1024**3


def run(*args):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, text=True).stdout.strip()


def reserve(image):
    # Loop zeroout/TRIM can punch holes in a previously preallocated image.
    # Repair allocation without writing into existing filesystem data.
    with image.open('r+b') as f:
        stat = os.fstat(f.fileno())
        missing = max(0, SIZE - stat.st_blocks * 512)
        if missing:
            disk = os.fstatvfs(f.fileno())
            if disk.f_bavail * disk.f_frsize < missing + RESERVE:
                return 'full'
            os.posix_fallocate(f.fileno(), 0, SIZE)
            os.fsync(f.fileno())
        return 'ready' if os.fstat(f.fileno()).st_blocks * 512 >= SIZE else 'error'


def handle(action, owner):
    if action not in ('status', 'ensure', 'release') or not re.fullmatch('[1-9][0-9]{0,18}', owner):
        return 'error'
    target = ROOT / owner
    image = IMAGES / (owner + '.ext4')
    if target.is_symlink() or image.is_symlink():
        return 'error'
    if not image.exists():
        if target.is_mount() or (target.exists() and any(target.iterdir())):
            return 'error'
        if action != 'ensure':
            return 'absent'
        stat = os.statvfs(IMAGES)
        if stat.f_bavail * stat.f_frsize < SIZE + RESERVE:
            return 'full'
        temp = IMAGES / (owner + '.new')
        try:
            with temp.open('xb') as f:
                os.posix_fallocate(f.fileno(), 0, SIZE)
                os.fsync(f.fileno())
            run('mkfs.ext4', '-q', '-m', '0', '-E',
                'nodiscard,lazy_itable_init=0,lazy_journal_init=0', temp)
            result = reserve(temp)
            if result != 'ready':
                return result
            temp.rename(image)
        finally:
            temp.unlink(missing_ok=True)
    if not image.is_file() or image.stat().st_size != SIZE:
        return 'error'
    if not target.is_mount():
        target.mkdir(mode=0o700, exist_ok=True)
        if any(target.iterdir()):
            return 'error'
        if action != 'release':
            result = reserve(image)
            if result != 'ready':
                return result
        run('mount', '-t', 'ext4', '-o', 'loop,nosuid,nodev,nodiscard', image, target)
    source = run('findmnt', '-n', '-o', 'SOURCE', '--mountpoint', target)
    if not re.fullmatch('/dev/loop[0-9]+',source) or run('losetup','-n','-O','BACK-FILE',source) != str(image):
        return 'error'
    if action == 'release':
        if any(p.name != 'lost+found' or not p.is_dir() or p.is_symlink() or any(p.iterdir()) for p in target.iterdir()):
            return 'ready'
        run('umount', target)
        target.rmdir()
        image.unlink()
        return 'absent'
    # Disable discard only on our verified loop device, including explicit fstrim.
    discard = Path('/sys/block') / Path(source).name / 'queue/discard_max_bytes'
    if discard.read_text().strip() != '0':
        discard.write_text('0\n')
    return reserve(image)


class Request(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(4)
        try:
            op, owner = self.rfile.readline(40).decode('ascii').split()
            result = handle(op, owner)
        except (ValueError, OSError, subprocess.SubprocessError) as err:
            print(type(err).__name__, flush=True)
            result = 'error'
        self.wfile.write((result+'\n').encode())


if __name__ == '__main__':
    os.umask(0o077)
    ROOT.mkdir(mode=0o700, exist_ok=True)
    IMAGES.mkdir(mode=0o700, exist_ok=True)
    socket = ROOT / '.quota.sock'
    if socket.is_socket():
        socket.unlink()
    with socketserver.UnixStreamServer(str(socket), Request) as server:
        server.serve_forever()
