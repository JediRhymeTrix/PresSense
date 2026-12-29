"""Read independently pinned enrollment materials. No signing or dispatch."""
from contextlib import contextmanager
import hashlib
import io
import os
import re
import stat
import sys
import zipfile

from alpha_solo_commission import REPO_ID
from initial_alpha_commission_subject import hex_id, integer, require
from initial_alpha_enrollment_kickoff import sealed_reader_matches
from initial_alpha_linux_seals import freeze
from managed_alpha_solo_observer import api_path

STATEMENT = "initial-alpha-commissioning.json"
COMMISSION_ARTIFACT = "initial-alpha-commissioning-evidence"
READER_ARTIFACT = "initial-alpha-commission-only-verifier"
READER_LIMIT = 96 * 1024 * 1024


def digest(blob):
    return hashlib.sha256(blob).hexdigest()


def leaf(value):
    return type(value) is str and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}", value)


def checked_archive(read, download_exact, pin, name, limits):
    require(integer(pin.artifact_id) and integer(pin.run_id)
            and hex_id(pin.source, 40) and hex_id(pin.archive_sha256, 64))
    endpoint = api_path(f"/actions/artifacts/{pin.artifact_id}")
    cap = sum(limits.values()) + 65536

    def metadata():
        info = read.json(endpoint)
        run = info.get("workflow_run") or {}
        require(info.get("id") == pin.artifact_id and info.get("name") == name
                and info.get("expired") is False and info.get("digest") == "sha256:" + pin.archive_sha256
                and integer(info.get("size_in_bytes")) and info["size_in_bytes"] <= cap
                and run.get("id") == pin.run_id and run.get("head_sha") == pin.source
                and run.get("repository_id") == REPO_ID and run.get("head_repository_id") == REPO_ID)
        return info["size_in_bytes"]

    size = metadata()
    raw = download_exact(endpoint + "/zip", cap)
    require(type(raw) is bytes and len(raw) == size and digest(raw) == pin.archive_sha256
            and metadata() == size)
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        members = z.infolist()
        require(len(members) == len(limits) and {m.filename for m in members} == set(limits))
        result = {}
        for m in members:
            require(not m.is_dir() and not (m.flag_bits & 1)
                    and stat.S_IFMT(m.external_attr >> 16) in (0, stat.S_IFREG)
                    and m.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                    and 0 < m.file_size <= limits[m.filename])
            with z.open(m) as stream:
                data = stream.read(limits[m.filename] + 1)
                require(len(data) == m.file_size and not stream.read(1))
            result[m.filename] = data
    return result


@contextmanager
def sealed_projection(image, expected_sha):
    require(sys.platform == "linux" and callable(getattr(os, "memfd_create", None)))
    writer = os.memfd_create("presense-commission-reader", os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING)
    reader = None
    try:
        os.fchmod(writer, 0o500)
        view = memoryview(image)
        while view:
            written = os.write(writer, view)
            require(written > 0)
            view = view[written:]
        freeze(writer)
        reader = os.open(f"/proc/self/fd/{writer}", os.O_RDONLY | os.O_CLOEXEC)
        require(sealed_reader_matches(reader, expected_sha))
        os.close(writer)
        writer = None
        yield reader
    finally:
        if reader is not None:
            os.close(reader)
        if writer is not None:
            os.close(writer)


@contextmanager
def load_original_material(read, approved, download_exact):
    """Yield (sealed reader fd, exact statement bytes, signed bundle bytes).

    The caller separately checks completed original run/attempt/job, owner
    approval and lease and invokes the measured reader to verify Sigstore.
    """
    require(sys.platform == "linux")
    cp, rp = approved.commission_artifact, approved.reader_artifact
    bundle, reader = approved.commission_bundle_leaf, approved.reader_leaf
    require(leaf(bundle) and bundle.endswith(".json") and bundle != STATEMENT and leaf(reader)
            and cp.artifact_id != rp.artifact_id and cp.archive_sha256 != rp.archive_sha256
            and hex_id(approved.subject_sha256, 64) and hex_id(approved.reader_sha256, 64))
    material = checked_archive(read, download_exact, cp, COMMISSION_ARTIFACT,
                               {STATEMENT: 8192, bundle: 1024 * 1024})
    require(digest(material[STATEMENT]) == approved.subject_sha256)
    image = checked_archive(read, download_exact, rp, READER_ARTIFACT, {reader: READER_LIMIT})[reader]
    require(digest(image) == approved.reader_sha256)
    with sealed_projection(image, approved.reader_sha256) as fd:
        yield fd, material[STATEMENT], material[bundle]
