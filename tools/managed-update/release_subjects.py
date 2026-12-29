"""Final subjects for an owner-reviewed run of release.yml.

The source and the approving actor are checked independently of these bytes.
The lower ships one enrollment envelope in addition to its managed archive.
The upper ships the managed archive and its index only.
"""
import os
import stat

import package_windows as core
import package_windows_first_enrollment as enrollment
from candidate_payload import (INDEX, LOWER, MANAGED_TAGS, FULL_TAGS, REPO, asset, canonical, checked_candidate,
                               core_manifest, inspect_archive, stage_candidate)
from reviewed_product_build_inputs import hold_compiled_outputs
from stock_enrollment_payload import verify_stock_enrollment_payload

FIRST = f"PresSense-{LOWER}-windows-x64-first-enrollment.zip"


def subjects(tag):
    names = {"managed":asset(tag), "index":INDEX}
    if tag == LOWER:
        names["first"] = FIRST
    return names


def keys(tag):
    return (*subjects(tag), "manifest", *(("companions",) if tag == LOWER else ()))


def _first_index(record):
    core.require(record["tag"] == LOWER and record["asset"] == asset(LOWER)
                 and record["target"] == core.TARGET, "unexpected initial subject")
    entry = dict(version=LOWER[1:], **{k:record[k] for k in ("target","asset","size","sha256")})
    return canonical(dict(schema=1, repository=REPO, tag=LOWER, channel="alpha",
                          source_commit=record["commit"], artifacts=[entry]))


def _stage_first(source, stage, tools, output, images, helpers):
    output.mkdir()
    entries = [dict(name=n, role=core.FILES[n], size=s, sha256=d)
               for n,(_,s,d) in sorted(images.items())]
    raw = core_manifest(source, LOWER, entries)
    manifest = core.digest(raw)
    companions = canonical(dict(schema=1, format=enrollment.FORMAT, target=core.TARGET,
                     tag=LOWER, commit=source, core_manifest_sha256=manifest, tool_protocol=1,
                     entries=[dict(name=n, role=enrollment.TOOLS[n], size=s, sha256=d)
                              for n,(_,s,d) in sorted(helpers.items())]))
    pins = core.digest(companions)
    made = enrollment.stage(stage, tools, raw, manifest, companions, pins, output / FIRST,
                            checked_core_output=output / asset(LOWER))
    record = made["core"]
    index = _first_index(record)
    with (output / INDEX).open("xb") as file:
        core.require(file.write(index) == len(index), "could not retain first index")
    return dict(managed=record["sha256"], index=core.digest(index), first=made["envelope_sha256"],
                manifest=manifest, companions=pins)


def stage_release(tag, source, stage, tools, output, embedded_pins, *, setup_expect=None):
    """Hold the exact seven compiler outputs until all final subjects are reread."""
    full = tag in FULL_TAGS
    leaves = set(core.FILES) | ({"camera", "setup"} if full else set())
    core.require(full == (setup_expect is not None) and tag in MANAGED_TAGS
                 and set(stage.iterdir()) == {stage / n for n in leaves}
                 and set(tools.iterdir()) == {tools / n for n in enrollment.TOOLS},
                 "exact application and companion images required")
    from contextlib import nullcontext
    core_hold = nullcontext({}) if full else hold_compiled_outputs({n:stage/n for n in core.FILES})
    with (core_hold as images,
          hold_compiled_outputs({n:tools/n for n in enrollment.TOOLS}) as helpers):
        core.require({n:row[2] for n,row in helpers.items()} == embedded_pins
                     and len({row[2] for row in (*images.values(), *helpers.values())}) == 7,
                     "product companions differ from desktop build pins")
        if tag == LOWER:
            pins = _stage_first(source, stage, tools, output, images, helpers)
        else:
            record, raw = stage_candidate(images, tag, source, output,
                                          full_stage=stage if full else None, setup_expect=setup_expect)
            pins = dict(managed=record["sha256"], index=core.digest((output / INDEX).read_bytes()),
                        manifest=core.digest(raw))
        check_release(output, tag, source, pins)
    return pins


def check_release(folder, tag, source, pins):
    core.require(set(pins) == set(keys(tag)) and len(set(pins.values())) == len(pins)
                 and all(core.HASH.fullmatch(pin) and int(pin,16) for pin in pins.values()),
                 "wrong final subject approval")
    if tag != LOWER:
        return checked_candidate(folder, tag, source, pins)
    lock = core.windows_stage if os.name == "nt" else core.posix_stage
    with lock(folder) as (names, opened):
        expected = set(subjects(LOWER).values())
        core.require(set(names()) == expected, "unexpected first subjects")
        managed, envelope, index = (opened(name) for name in (asset(tag), FIRST, INDEX))
        for image in (managed, envelope, index):
            facts = os.fstat(image.fileno())
            core.require(stat.S_ISREG(facts.st_mode) and facts.st_nlink == 1, "aliased final file")
        record, raw = inspect_archive(managed, tag, source)
        data = index.read(8193)
        size = os.fstat(envelope.fileno()).st_size
        core.require(0 < size <= enrollment.MAX_OUTER and record["sha256"] == pins["managed"]
                     and core.digest(raw) == pins["manifest"] and data == _first_index(record)
                     and core.digest(data) == pins["index"], "different first subjects")
        core.require(verify_stock_enrollment_payload(managed, envelope, tag=tag, source=source,
                     measured_managed=record, managed_manifest_sha256=pins["manifest"],
                     companion_manifest_sha256=pins["companions"], archive_sha256=pins["first"],
                     archive_size=size) and set(names()) == expected, "enrollment subject changed")
        return record
