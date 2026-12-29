"""Linux x86-64 memfd seals, including Python builds without named constants."""
import os
import sys

# Linux UAPI: include/uapi/linux/fcntl.h and
# include/uapi/asm-generic/fcntl.h (F_LINUX_SPECIFIC_BASE = 1024).
_VALUES = {"F_ADD_SEALS": 1033, "F_GET_SEALS": 1034, "F_SEAL_SEAL": 1,
           "F_SEAL_SHRINK": 2, "F_SEAL_GROW": 4, "F_SEAL_WRITE": 8}
_REQUIRED = 0x0f


def _linux_seals():
    if sys.platform != "linux" or os.uname().machine != "x86_64":
        raise OSError("Unsupported seal ABI")
    import fcntl
    if any(getattr(fcntl, name, expected) != expected for name, expected in _VALUES.items()):
        raise OSError("Mismatched Linux seal constants")
    return fcntl


def immutable_readonly(fd):
    fcntl = _linux_seals()
    return ((fcntl.fcntl(fd, fcntl.F_GETFL) & os.O_ACCMODE) == os.O_RDONLY
            and (fcntl.fcntl(fd, _VALUES["F_GET_SEALS"]) & _REQUIRED) == _REQUIRED)


def freeze(fd):
    fcntl = _linux_seals()
    fcntl.fcntl(fd, _VALUES["F_ADD_SEALS"], _REQUIRED)
    if (fcntl.fcntl(fd, _VALUES["F_GET_SEALS"]) & _REQUIRED) != _REQUIRED:
        raise OSError("Required Linux seals were not installed")
