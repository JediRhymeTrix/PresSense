"""Build one deterministic, offline Windows managed core ZIP from reviewed bytes.

This tool does not authenticate provenance itself. Supply the manifest digest from
an independently verified, authorized build record; do not derive it from the
manifest sitting next to an untrusted stage. No code in the archive is executed.
"""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct
import tempfile
import zlib

FILES = {
    "pressense-launcher.exe": "bootstrap",
    "pressense-desktop.exe": "desktop",
    "pressensectl.exe": "cli",
    "pressense.exe": "helper",
}
FORMAT = "pressense-windows-managed-zip32-v1"
TARGET = "windows-x64-managed-v1"
FLAVOR = "managed-core"
TAG = re.compile(r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:alpha|beta|rc)\.[1-9][0-9]*)?")
HASH = re.compile(r"[0-9a-f]{64}")
MAX_MANIFEST = 16384
MAX_ENTRY = 96 * 1024 * 1024
MAX_EXPANDED = 160 * 1024 * 1024
MAX_PACKAGE = 128 * 1024 * 1024
BLOCK = 1024 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(b):
    return hashlib.sha256(b).hexdigest()


def unique(pairs):
    out = {}
    for k, v in pairs:
        require(k not in out, "duplicate manifest property")
        out[k] = v
    return out


def inventory(raw, expected):
    require(len(raw) <= MAX_MANIFEST and HASH.fullmatch(expected) and digest(raw) == expected,
            "unapproved manifest digest")
    obj = json.loads(raw, object_pairs_hook=unique)
    require(type(obj) is dict and set(obj) == {"schema", "format", "target", "flavor", "tag", "commit", "entries"},
            "invalid manifest shape")
    require(type(obj["schema"]) is int and obj["schema"] == 1 and obj["format"] == FORMAT
            and obj["target"] == TARGET and obj["flavor"] == FLAVOR, "wrong managed format/target/flavor")
    require(type(obj["tag"]) is str and len(obj["tag"]) <= 64 and TAG.fullmatch(obj["tag"]), "invalid tag")
    require(type(obj["commit"]) is str and re.fullmatch(r"[0-9a-f]{40}", obj["commit"])
            and obj["commit"] != "0" * 40, "invalid exact source revision")
    require(type(obj["entries"]) is list and len(obj["entries"]) == 4, "wrong managed inventory")
    entries = {}
    seen_hash = set()
    for row in obj["entries"]:
        require(type(row) is dict and set(row) == {"name", "role", "size", "sha256"}, "invalid entry shape")
        name = row["name"]
        require(type(name) is str and name in FILES and name not in entries and row["role"] == FILES[name],
                "unexpected, wrong-case, duplicate, or wrong-role file")
        sha, size = row["sha256"], row["size"]
        require(type(size) is int and 0 < size <= MAX_ENTRY and type(sha) is str and HASH.fullmatch(sha)
                and sha not in seen_hash, "invalid or reused image identity")
        entries[name] = (size, sha)
        seen_hash.add(sha)
    require(sum(v[0] for v in entries.values()) <= MAX_EXPANDED, "expanded inventory too large")
    return obj, entries


@contextlib.contextmanager
def windows_stage(root, *, directory_check=None, file_check=None, borrow_files=False):
    """Hold each NTFS directory with share-accounted listing and each image read-only."""
    import ctypes as c
    from ctypes import wintypes as w
    import msvcrt

    kernel = c.WinDLL("kernel32", use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, w.LPVOID, w.DWORD, w.DWORD, w.HANDLE]
    create.restype = w.HANDLE
    close = kernel.CloseHandle
    close.argtypes = [w.HANDLE]
    close.restype = w.BOOL
    path_of = kernel.GetFinalPathNameByHandleW
    path_of.argtypes = [w.HANDLE, w.LPWSTR, w.DWORD, w.DWORD]
    path_of.restype = w.DWORD
    drive_type = kernel.GetDriveTypeW
    drive_type.argtypes = [w.LPCWSTR]
    drive_type.restype = w.UINT
    volume = kernel.GetVolumeNameForVolumeMountPointW
    volume.argtypes = [w.LPCWSTR, w.LPWSTR, w.DWORD]
    volume.restype = w.BOOL
    dos_device = kernel.QueryDosDeviceW
    dos_device.argtypes = [w.LPCWSTR, w.LPWSTR, w.DWORD]
    dos_device.restype = w.DWORD
    file_volume = kernel.GetVolumeInformationByHandleW
    file_volume.argtypes = [w.HANDLE, w.LPWSTR, w.DWORD, w.LPVOID, w.LPVOID, w.LPVOID, w.LPWSTR, w.DWORD]
    file_volume.restype = w.BOOL
    info = kernel.GetFileInformationByHandleEx
    info.argtypes = [w.HANDLE, c.c_int, w.LPVOID, w.DWORD]
    info.restype = w.BOOL
    flags = 0x00200000 # OPEN_REPARSE_POINT
    read_attrs_and_list = 0x81
    invalid = c.c_void_p(-1).value

    def open_handle(path, directory):
        raw = create(str(path), (read_attrs_and_list | (0x20000 if directory_check else 0)) if directory else 0x80000000,
                     3 if directory else 1, None, 3, flags | (0x02000000 if directory else 0), None)
        if raw is None or raw == invalid:
            raise OSError(c.get_last_error(), "could not pin input")
        return raw

    class Attr(c.Structure):
        _fields_ = [("attrs", w.DWORD), ("tag", w.DWORD)]

    def validate(raw, path, directory, volume_root):
        a, buf, fs = Attr(), c.create_unicode_buffer(32768), c.create_unicode_buffer(32)
        n = path_of(raw, buf, len(buf), 1) # VOLUME_NAME_GUID | FILE_NAME_NORMALIZED
        require(n and n < len(buf) and
                buf.value.casefold() == (volume_root + str(path)[3:]).casefold(), "redirected input path")
        require(info(raw, 9, c.byref(a), c.sizeof(a)) and a.attrs & 0x400 == 0 and
                bool(a.attrs & 0x10) == directory, "source is a reparse point or wrong file kind")
        require(file_volume(raw, None, 0, None, None, None, fs, len(fs)) and
                fs.value == "NTFS", "source is not local NTFS")

    require(re.fullmatch(r"[A-Za-z]:\\", root.anchor), "expected ordinary drive-letter stage")
    win_root, mapping = c.create_unicode_buffer(128), c.create_unicode_buffer(1024)
    require(drive_type(root.anchor) == 3 and dos_device(root.drive, mapping, len(mapping))
            and re.fullmatch(r"\\Device\\HarddiskVolume[0-9]+", mapping.value)
            and volume(root.anchor, win_root, len(win_root)), "expected local fixed-volume stage")
    with contextlib.ExitStack() as stack:
        for part in reversed((root, *root.parents[:-1])):
            raw = open_handle(part, True)
            stack.callback(close, raw)
            validate(raw, part, True, win_root.value)
            if directory_check is not None:
                directory_check(raw)
        def names():
            return os.listdir(root)
        def image(name):
            path = root / name
            raw = open_handle(path, False)
            try:
                validate(raw, path, False, win_root.value)
                if file_check is not None:
                    file_check(raw)
            except BaseException:
                close(raw)
                raise
            if borrow_files:
                stack.callback(close,raw)

                @contextlib.contextmanager
                def reader():
                    import _winapi
                    process = _winapi.GetCurrentProcess()
                    read = _winapi.DuplicateHandle(process,raw,process,0,False,2)
                    try:
                        fd = msvcrt.open_osfhandle(read,os.O_RDONLY | os.O_BINARY)
                    except BaseException:
                        close(read)
                        raise
                    with os.fdopen(fd,"rb") as file:
                        # DuplicateHandle shares the original file object's cursor.
                        # An earlier measurement may have consumed the entire file.
                        file.seek(0)
                        yield file

                return reader
            try:
                fd = msvcrt.open_osfhandle(raw,os.O_RDONLY | os.O_BINARY)
            except BaseException:
                close(raw)
                raise
            return stack.enter_context(os.fdopen(fd,"rb"))
        yield names, image


@contextlib.contextmanager
def posix_stage(root):
    flags = os.O_CLOEXEC | os.O_NOFOLLOW
    with contextlib.ExitStack() as stack:
        directory = os.open("/", os.O_RDONLY | os.O_DIRECTORY | flags)
        stack.callback(os.close, directory)
        for name in root.parts[1:]:
            directory = os.open(name, os.O_RDONLY | os.O_DIRECTORY | flags, dir_fd=directory)
            stack.callback(os.close, directory)
        def names():
            return os.listdir(directory)
        def image(name):
            fd = os.open(name, os.O_RDONLY | os.O_NONBLOCK | flags, dir_fd=directory)
            file = stack.enter_context(os.fdopen(fd, "rb"))
            require(os.fstat(fd).st_dev == os.fstat(directory).st_dev, "cross-device input")
            return file
        yield names, image


def validate_pe(file, *, dll=False):
    head = file.read(64)
    require(len(head) == 64 and head[:2] == b"MZ", "expected Windows PE image")
    offset, = struct.unpack_from("<I", head, 60)
    require(64 <= offset <= 4096, "invalid PE offset")
    file.seek(offset)
    hdr = file.read(26)
    require(len(hdr) == 26 and hdr[:4] == b"PE\x00\x00", "invalid PE header")
    machine, n_sections, _, _, _, optional, characteristics, magic = struct.unpack("<HHIIIHHH", hdr[4:])
    require(machine == 0x8664 and 0 < n_sections <= 96 and optional >= 112 and magic == 0x20b
            and (characteristics & 0x0002) and bool(characteristics & 0x2000) is dll, "expected exact x64 PE32+ image kind")
    file.seek(0)


def sample(file, limit, output=None):
    file.seek(0)
    sha, crc, count = hashlib.sha256(), 0, 0
    while chunk := file.read(BLOCK):
        count += len(chunk)
        require(count <= limit, "source exceeded reviewed byte count")
        sha.update(chunk)
        crc = zlib.crc32(chunk, crc)
        if output is not None:
            output.write(chunk)
    return count, sha.hexdigest(), crc


def package(stage, raw_manifest, expected_manifest, output):
    plan, entries = inventory(raw_manifest, expected_manifest)
    root, target = Path(stage), Path(output)
    for path in (root, target):
        require(path.is_absolute() and all(p not in (".", "..") for p in path.parts), "expected absolute fixed path")
    require(target.name == f"PresSense-{plan['tag']}-windows-x64-managed.zip", "wrong managed asset name")
    require(not target.is_relative_to(root) and
            not target.parent.resolve().is_relative_to(root.resolve()), "output must be outside the approved stage")
    overhead = 22 + sum(76 + 2 * len(name) for name in FILES)
    require(overhead + sum(v[0] for v in entries.values()) <= MAX_PACKAGE, "stored package exceeds archive limit")
    pin = windows_stage if os.name == "nt" else posix_stage
    with pin(root) as (names, open_image):
        require(sorted(names()) == sorted(FILES), "stage must contain only the four exact files")
        images, checked = {}, {}
        for name in sorted(FILES):
            file = open_image(name)
            st = os.fstat(file.fileno())
            require(stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and st.st_size == entries[name][0],
                    "source is not a single regular image of the reviewed size")
            validate_pe(file)
            result = sample(file, entries[name][0])
            require(result[:2] == entries[name], "source bytes differ from manifest")
            images[name], checked[name] = file, result
        fs, temporary = tempfile.mkstemp(prefix=".managed-zip-", dir=target.parent)
        try:
            with os.fdopen(fs, "w+b") as data:
                central = bytearray()
                for name, item in images.items():
                    n = name.encode("ascii")
                    size, _, crc = checked[name]
                    offset = data.tell()
                    data.write(struct.pack("<I5H3I2H", 0x04034B50, 20, 0, 0, 0, 33, crc, size, size, len(n), 0) + n)
                    require(sample(item, size, data) == checked[name], "source changed while copying")
                    central += struct.pack("<I6H3I5H2I", 0x02014B50, 20, 20, 0, 0, 0, 33, crc, size, size,
                                           len(n), 0, 0, 0, 0, 0, offset) + n
                central_offset = data.tell()
                data.write(central)
                data.write(struct.pack("<I4H2IH", 0x06054B50, 0, 0, 4, 4, len(central), central_offset, 0))
                require(data.tell() <= MAX_PACKAGE and sorted(names()) == sorted(FILES),
                        "unexpected stage changes or archive size")
                data.flush()
                os.fsync(data.fileno())
                size, sha, _ = sample(data, MAX_PACKAGE)
            os.link(temporary, target) # publish without silently replacing any prior output
        finally:
            os.unlink(temporary)
    return {"format": FORMAT, "target": TARGET, "flavor": FLAVOR, "tag": plan["tag"], "commit": plan["commit"],
            "asset": target.name, "size": size, "sha256": sha, "input_manifest_sha256": expected_manifest}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True)
    parser.add_argument("--manifest", required=True)
    parser.add_argument("--expected-manifest-sha256", required=True)
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    try:
        with open(args.manifest, "rb") as manifest:
            raw = manifest.read(MAX_MANIFEST + 1)
        print(json.dumps(package(args.stage, raw, args.expected_manifest_sha256, args.output), sort_keys=True))
    except (OSError, ValueError, struct.error) as error:
        parser.exit(1, f"Managed package refused: {error}\n")


if __name__ == "__main__":
    main()
