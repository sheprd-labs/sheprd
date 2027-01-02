"""Run identically here and over SSH. Only an explicit install writes files."""
import base64
import errno
import fcntl
import hashlib
from itertools import islice
import json
import os
import platform
import re
import shutil
import stat
import sys
import tempfile
from pathlib import Path

HOME = Path.home()
ROOT = HOME / ".agents" / "skills"
BACKUPS = HOME / ".agents" / ".sheprd-backups"
SLUG = r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,95}"
MOUNT_BACKUPS = ROOT / ".sheprd-backups"
LIMIT = 4 * 1024 * 1024
MAX_ENTRIES = 1024
MAX_SKILLS = 512
MANAGED = b"<!-- herdr-gpui-managed-skill v1"


class CapacityError(Exception):
    """The whole inventory is incomplete, so no copy may be proposed."""


def capacity():
    return [64 * 1024 * 1024, 16384]


def charge(budget, size=0, entries=0):
    budget[0] -= size
    budget[1] -= entries
    if min(budget) < 0:
        raise CapacityError("Skill inventory exceeds 64 MiB or 16,384 entries")


def require(test, message):
    if not test:
        raise ValueError(message)


def directory(path, create=False):
    if create:
        path.mkdir(exist_ok=True, mode=0o700)
    require(not path.is_symlink() and (not path.exists() or path.is_dir()),
            "Expected an ordinary directory")


def valid_path(name):
    parts = name.split("/")
    require(len(name) < 512 and len(parts) <= 12 and all(
        re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_. +@-]*", p)
        and not p.lower().endswith((".pem", ".key", ".p12", ".pfx"))
        and p.lower() not in {"id_rsa", "id_ed25519", "credentials.json", "auth.json"}
        for p in parts), "Unsafe, hidden or unsupported path")


def entries(folder, maximum):
    with os.scandir(folder) as listing:
        names = sorted(entry.name for entry in islice(listing, maximum + 1))
    require(len(names) <= maximum, "Too many entries")
    return names


def bundle(path, budget, source=False, collect=False, measure=False):
    """Walk without following links. Hash lengths, paths and executable bits too."""
    directory(path)
    files = {}
    remaining = LIMIT
    slots = MAX_ENTRIES
    managed = False
    digest = hashlib.sha256()

    def walk(parent, prefix):
        nonlocal remaining, slots, managed
        count = 0
        for name in entries(parent, 512):
            relative = prefix + name
            if source and relative in (".installed-by-app", ".DS_Store"):
                continue
            valid_path(relative)
            slots -= 1
            require(slots >= 0 and len(files) < 256, "Too many files or entries")
            charge(budget, entries=1)
            mode = os.stat(name, dir_fd=parent, follow_symlinks=False).st_mode
            is_dir = stat.S_ISDIR(mode)
            require(is_dir or stat.S_ISREG(mode), "Link or special file")
            flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
            fd = os.open(name, flags | (os.O_DIRECTORY if is_dir else 0), dir_fd=parent)
            try:
                count += 1
                if is_dir:
                    walk(fd, relative + "/")
                    continue
                info = os.fstat(fd)
                require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "Linked file")
                require(info.st_size <= remaining, "Skill size limit exceeded")
                if measure:
                    charge(budget, size=info.st_size)
                    remaining -= info.st_size
                    files[relative] = None
                    continue
                with os.fdopen(fd, "rb", closefd=False) as stream:
                    data = stream.read(min(remaining, budget[0]) + 1)
                charge(budget, size=len(data))
                remaining -= len(data)
                require(remaining >= 0, "Skill size limit exceeded")
                if relative == "SKILL.md":
                    managed = MANAGED in data
                executable = bool(info.st_mode & 0o111)
                digest.update(relative.encode() + b"\0" + bytes([executable]))
                digest.update(len(data).to_bytes(8, "big"))
                digest.update(data)
                files[relative] = ([executable, base64.b64encode(data).decode("ascii")]
                                   if collect else None)
            finally:
                os.close(fd)
        require(count, "Empty directory")

    root = os.open(path, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
    try:
        walk(root, "")
    finally:
        os.close(root)
    require("SKILL.md" in files, "Missing SKILL.md")
    require(not managed, "Sheprd manages this skill separately")
    return digest.hexdigest(), files


def folders(replacing=None):
    if not ROOT.exists():
        return
    names = [n for n in entries(ROOT, 1025) if n != MOUNT_BACKUPS.name]
    require(len(names) <= 1024, "Too many entries in skills directory")
    if replacing is not None and replacing not in names and len(names) >= 1024:
        raise CapacityError("Too many entries in skills directory")
    count = int(replacing is not None)
    for name in names:
        entry = ROOT / name
        if name == replacing or not re.fullmatch(SLUG, name):
            continue
        if not (entry.is_symlink() or entry.is_dir()):
            continue
        count += 1
        if count > MAX_SKILLS:
            raise CapacityError("Too many skills")
        yield entry


def inventory(local):
    items = {}
    budget = capacity()
    for entry in folders():
        try:
            digest, files = bundle(entry, budget, local)
            items[entry.name] = {"digest": digest, "paths": list(files) if local else []}
        except (ValueError, OSError):
            items[entry.name] = {"digest": None, "paths": []}
    # Optional renderer checks use fixed names only. Never execute a skill or
    # interpret commands in an inventory or in third-party Markdown.
    search = os.environ.get("PATH", "") + ":/opt/homebrew/bin:/usr/local/bin"
    missing = [cmd for cmd in ("ffmpeg", "ffprobe", "rsync") if not shutil.which(cmd, path=search)]
    renderer = Path(os.environ.get("BLOODSHOT", HOME / "code/bloodshot")) / "scripts/bloodshot"
    if not renderer.is_file() or not os.access(renderer, os.X_OK):
        missing.append("Bloodshot")
    return {"system": platform.system(), "arch": platform.machine(),
            "missing": missing, "skills": items}


def check_recovery():
    for root in (BACKUPS, MOUNT_BACKUPS):
        pending = root / ".pending"
        directory(root)
        directory(pending)
        if pending.exists():
            with os.scandir(pending) as listing:
                if next(listing, None) is not None:
                    raise ValueError(f"Interrupted update. Check ~/{pending.relative_to(HOME)} "
                                     "before syncing again.")


def preserve(destination):
    # The first rename itself records the unfinished transaction. A bind
    # mount may reject a rename even when both st_dev values are identical.
    for root in (BACKUPS, MOUNT_BACKUPS):
        pending = root / ".pending"
        directory(root, True)
        directory(pending, True)
        backup = pending / destination.name
        try:
            destination.rename(backup)
        except OSError as error:
            if root == BACKUPS and error.errno == errno.EXDEV:
                continue
            raise
        return backup


def publish(stage, destination, before):
    exists = os.path.lexists(destination)
    require(exists == (before is not None), "Destination changed. Refresh skills.")
    backup = None
    if exists:
        require(bundle(destination, capacity())[0] == before,
                "Destination changed. Refresh skills.")
        backup = preserve(destination)
    try:
        if backup:
            require(bundle(backup, capacity())[0] == before, "Destination changed")
        require(not os.path.lexists(destination), "Destination changed")
        stage.rename(destination)
        if backup:
            final = tempfile.mkdtemp(dir=backup.parent.parent, prefix=destination.name + "-")
            backup.rename(Path(final) / destination.name)
    except Exception:
        if backup and not os.path.lexists(destination):
            backup.rename(destination)
            try:
                backup.parent.rmdir()
            except OSError:
                pass
        raise


def install(name, request):
    fd = os.open(ROOT, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        check_recovery()
        budget = capacity()
        for entry in folders(replacing=name):
            try:
                bundle(entry, budget, measure=True)
            except (ValueError, OSError):
                continue  # Same unsupported folders as inventory().
        # Stages stay on the skills mount, under the one reserved root entry.
        # Even a killed process cannot consume a slot needed to restore a skill.
        directory(MOUNT_BACKUPS, True)
        with tempfile.TemporaryDirectory(dir=MOUNT_BACKUPS, prefix=".incoming-") as work:
            stage = Path(work) / name
            stage.mkdir(mode=0o700)
            files = request["files"]
            require(0 < len(files) <= 256, "Invalid bundle")
            for path, (executable, encoded) in files.items():
                valid_path(path)
                target = stage / path
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as output:
                    output.write(base64.b64decode(encoded, validate=True))
                target.chmod(0o700 if executable else 0o600)
            require(bundle(stage, budget)[0] == request["digest"], "Invalid content")
            publish(stage, ROOT / name, request["before"])
    finally:
        os.close(fd)
    return True


def main(request):
    action = request["action"]
    require(action in ("scan", "read", "install"), "Unknown action")
    directory(ROOT.parent, action == "install")
    directory(ROOT, action == "install")
    if action == "scan":
        if not ROOT.exists():
            check_recovery()
            return inventory(request["local"])
        fd = os.open(ROOT, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
            check_recovery()
            return inventory(request["local"])
        finally:
            os.close(fd)
    name = request["name"]
    require(re.fullmatch(SLUG, name), "Invalid skill name")
    if action == "read":
        digest, files = bundle(ROOT / name, capacity(), source=True, collect=True)
        require(digest == request["digest"], "Source changed. Refresh skills.")
        return files
    return install(name, request)


if __name__ == "__main__":
    try:
        print(json.dumps(main(json.load(sys.stdin))))
    except (CapacityError, OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(str(error))
