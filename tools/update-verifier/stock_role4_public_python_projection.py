
"""Same-held-archive projection of the one approved public PSF runtime."""
import hashlib
import io
import os
from zipfile import ZipFile

import build_detached_stock_role4 as linker
import package_windows as core
from hosted_owner_original import canonical, require
from stock_role4_host_material import _copy_bytes, _copy_checked, _plain_zip

PUBLIC_PYTHON_EMBED_ASSET="python-3.12.10-embed-amd64.zip"
PUBLIC_PYTHON_EMBED_URL="https://www.python.org/ftp/python/3.12.10/"+PUBLIC_PYTHON_EMBED_ASSET
PUBLIC_PYTHON_EMBED_SHA256="4acbed6dd1c744b0376e3b1cf57ce906f9dc9e95e68824584c8099a63025a3c3"
PUBLIC_PYTHON_EMBED_SIZE=11_133_606
PTH="python312._pth"
PTH_BYTES=b".\npython312.zip\n"
MAX_LEAF=16*1024**2
MAX_TOTAL=64*1024**2
ROOT_LEAVES=frozenset((
    "python.exe","pythonw.exe","python312.dll","python3.dll","vcruntime140.dll","vcruntime140_1.dll",
    "LICENSE.txt","pyexpat.pyd","select.pyd","unicodedata.pyd","winsound.pyd","_asyncio.pyd",
    "_bz2.pyd","_ctypes.pyd","_decimal.pyd","_elementtree.pyd","_hashlib.pyd","_lzma.pyd",
    "_msi.pyd","_multiprocessing.pyd","_overlapped.pyd","_queue.pyd","_socket.pyd","_sqlite3.pyd",
    "_ssl.pyd","_uuid.pyd","_wmi.pyd","_zoneinfo.pyd","libcrypto-3.dll","libffi-8.dll",
    "libssl-3.dll","sqlite3.dll","python312.zip",PTH,"python.cat",
))

def _exact_archive(held_zip, approved_zip_sha256, current):
    require(callable(current) and current() is True and
            approved_zip_sha256==PUBLIC_PYTHON_EMBED_SHA256,
            "official fixed embeddable Python ZIP has not been independently approved")
    st=os.fstat(held_zip.fileno())
    require(st.st_nlink==1 and st.st_size==PUBLIC_PYTHON_EMBED_SIZE and
            core.sample(held_zip,PUBLIC_PYTHON_EMBED_SIZE)[:2]==(PUBLIC_PYTHON_EMBED_SIZE,approved_zip_sha256),
            "held public embeddable ZIP identity, length or digest differs")
    require(current() is True,"original Python archive scope expired")
    held_zip.seek(0)

def _members(z):
    rows=_plain_zip(z)
    require(len(z.infolist())==len(ROOT_LEAVES) and set(rows)==ROOT_LEAVES and
            all(0<x.file_size<=MAX_LEAF for x in rows.values()) and
            sum(x.file_size for x in rows.values())<=MAX_TOTAL,
            "unexpected official embeddable Python member set")
    return rows

def _measure(z,rows,current):
    manifest={}
    for name,member in sorted(rows.items()):
        require(current() is True,"official embeddable Python original expired")
        with z.open(member) as source:
            if name in {"python.exe","pythonw.exe"}:
                core.validate_pe(source)
            size,digest,_=core.sample(source,member.file_size)
            require(size==member.file_size,"official public Python member was truncated")
        # Keep every official root leaf byte-for-byte except the isolated
        # import-map text. In particular python312.zip is never expanded.
        if name==PTH:
            manifest[name]=[len(PTH_BYTES),core.digest(PTH_BYTES)]
        else:
            manifest[name]=[size,digest]
    raw=canonical(dict(schema="presense-role4-go-inputs-v1",kind="role4-python",files=manifest))
    linker._inventory(raw,hashlib.sha256(raw).hexdigest(),"role4-python")
    require(current() is True,"official public Python original ended before measurement")
    return raw,manifest

def measure_public_python_embed(held_zip, approved_zip_sha256, *, current):
    """Return the portable output inventory; write and execute nothing."""
    _exact_archive(held_zip,approved_zip_sha256,current)
    with ZipFile(held_zip) as z:
        raw,_=_measure(z,_members(z),current)
    _exact_archive(held_zip,approved_zip_sha256,current)
    return raw

def extract_public_python_embed(held_zip, approved_zip_sha256, expected_inventory, fresh_destination, *, current):
    """Copy only exact runtime bytes from this held archive, never an installed tree."""
    require(fresh_destination.is_absolute() and fresh_destination.parent.resolve(strict=True)==fresh_destination.parent
            and not fresh_destination.exists() and fresh_destination.name=="python",
            "fresh exact portable Python projection directory required")
    _exact_archive(held_zip,approved_zip_sha256,current)
    with ZipFile(held_zip) as z:
        rows=_members(z)
        raw,manifest=_measure(z,rows,current)
        require(type(expected_inventory) is bytes and raw==expected_inventory,
                "measured embeddable runtime projection differs from the reviewed inventory")
        require(current() is True,"public Python original expired before projection")
        fresh_destination.mkdir()
        for name,(size,sha) in sorted(manifest.items()):
            if name==PTH:
                with io.BytesIO(PTH_BYTES) as generated:
                    _copy_checked(generated,size,sha,fresh_destination/name,current=current)
            else:
                with z.open(rows[name]) as source:
                    _copy_checked(source,size,sha,fresh_destination/name,current=current)
    _exact_archive(held_zip,approved_zip_sha256,current)
    return manifest
