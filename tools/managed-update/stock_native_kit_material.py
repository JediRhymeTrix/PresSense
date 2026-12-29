"""Retain measured local native roles for the exact protected compiler original.

This accepts no raw artifact, lease, source policy, or role approval from argv.
The commissioned provider owns the original compiler output handles, separately
approved manifest, externally measured Job/event, and local NTFS ACL sealer.
"""
from contextlib import contextmanager
import os

import check_commissioned_role_kit as kit
import package_reviewed_windows_pair as policy
import package_windows as core
from stock_same_run_native_provider import HeldStockNativeRoleKit, exact_isolated_job


def read_only_native_image(file):
    """Accept only the kernel access of an already read-held ordinary input."""
    import ctypes as c
    from ctypes import wintypes as w
    import msvcrt
    query=c.WinDLL("ntdll").NtQueryObject
    query.argtypes=(w.HANDLE,w.LONG,w.LPVOID,w.ULONG,w.LPVOID)
    query.restype=w.LONG
    data=(w.DWORD*14)()
    have=query(msvcrt.get_osfhandle(file.fileno()),0,data,c.sizeof(data),None)==0
    rights=data[1]
    return have and rights&0x81==0x81 and not rights&~0x120089


def measured_native_roles(images,pins):
    """Validate retained candidate bytes before any write into the role-kit namespace."""
    core.require(type(images) is dict and type(pins) is dict and set(images)==set(pins)==set(kit.ROLES),
                 "exact measured four-role holds are required")
    observed={}
    identities=set()
    for role,leaf in kit.ROLES.items():
        f=images[role]
        st=os.fstat(f.fileno())
        identity=(st.st_dev,st.st_ino)
        core.require(read_only_native_image(f) and st.st_ino and st.st_nlink==1 and identity not in identities
                     and 0<st.st_size<=core.MAX_ENTRY,
                     "a retained native role is aliased or not a bounded Windows image")
        core.validate_pe(f)
        core.require(core.sample(f,st.st_size)[:2]==(st.st_size,pins[role]),
                     "measured native role does not match the separate reviewed role-kit policy")
        identities.add(identity)
        observed[leaf]=(f,st.st_size,pins[role])
    return observed


@contextmanager
def hold_measured_native_role_kit(*,scope,raw_manifest,outputs,seal_entry,current_native):
    """Make only these four held reviewed native roles available to the same compiler Job."""
    core.require(os.name=="nt" and type(scope) is HeldStockNativeRoleKit and callable(current_native)
                 and callable(seal_entry),"protected same-run native role custody is required")

    def current():
        core.require(exact_isolated_job(scope) and current_native(scope) is True,
                     "same-run role kit is not the independently retained original")

    current()
    location=scope.directory
    scratch=location.parent
    from pathlib import Path
    anticipated=Path("C:/PresSense-Hosted-Build-Only")/str(scope.run)/"scratch"/"same-run-native-role-kit"
    core.require(type(scope.run) is int and 0<scope.run<10**16 and location==anticipated
                 and scratch.resolve(strict=True)==scratch and not location.exists(),
                 "wrong or already populated original same-run role namespace")
    core.require(type(raw_manifest) is bytes,"a separate independently reviewed role manifest is required")
    pins=kit.reviewed(raw_manifest,scope.manifest_sha256,scope.source,scope.tree)
    with core.windows_stage(scratch,directory_check=policy.admin_owned_handle):
        measured=measured_native_roles(outputs,pins)
        current()
        location.mkdir()
        for name,(image,sz,digest) in measured.items():
            current()
            with (location/name).open("xb") as destination:
                core.require(core.sample(image,sz,destination)[:2]==(sz,digest),
                             "measured original native bytes changed during local copy")
                destination.flush()
                os.fsync(destination.fileno())
            seal_entry(location/name,directory=False)
        current()
        with (location/kit.LEAF).open("xb") as record:
            record.write(raw_manifest)
            record.flush()
            os.fsync(record.fileno())
        seal_entry(location/kit.LEAF,directory=False)
        seal_entry(location,directory=True)
        with core.windows_stage(location,directory_check=policy.admin_owned_handle,
                                file_check=policy.admin_owned_handle) as (names,held):
            core.require(set(names())=={kit.LEAF,*measured},"role kit namespace changed")
            core.require(policy.plain_read(held,kit.LEAF,4096)==raw_manifest,"role kit policy bytes changed")
            for name,(_,sz,digest) in measured.items():
                f=held(name)
                st=os.fstat(f.fileno())
                core.require(st.st_nlink==1 and st.st_size==sz,"local role kit native image changed")
                core.validate_pe(f)
                core.require(core.sample(f,sz)[:2]==(sz,digest),"local role kit bytes differ from measured output")
            current()
            yield scope
            current()
            core.require(set(names())=={kit.LEAF,*measured},"role kit namespace changed during the original compiler")
