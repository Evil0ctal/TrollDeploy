#!/usr/bin/env python3
"""Reproducibility script for TrollDeploy's MBDB golden fixtures.

The `single_file.mbdb` and `with_properties.mbdb` files alongside this
script are the byte-exact output of upstream `sparserestore/mbdb.py`
(JJTech0130/TrollRestore, MIT) when driven with two canonical
`MbdbRecord` inputs. The Rust encoder in
`crates/trolldeploy-core/src/backup/mbdb.rs` is byte-compared against
these fixtures by `tests/mbdb_golden.rs`.

To regenerate them (only needed if upstream's format ever changes or
if the Rust test needs new fixtures):

  1. Download TrollRestore-main from
     https://github.com/JJTech0130/TrollRestore
  2. Copy `sparserestore/mbdb.py` next to this script as
     `upstream_mbdb.py` (the upstream `__init__.py` depends on
     pymobiledevice3 which we do NOT want as a build-time dep).
  3. Run `python3 -I generate.py`.
  4. Commit the regenerated `.mbdb` files.

Inputs are documented inline below so the Rust test can use the same
field values verbatim.
"""
import os
import sys
from hashlib import sha1

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

try:
    from upstream_mbdb import Mbdb, MbdbRecord, _FileMode  # type: ignore
except ImportError:
    print(
        "upstream_mbdb.py not found — see docstring; this script is "
        "reproducibility documentation, not a build step.",
        file=sys.stderr,
    )
    sys.exit(2)

DEFAULT_MODE = (
    _FileMode.S_IRUSR
    | _FileMode.S_IWUSR
    | _FileMode.S_IXUSR
    | _FileMode.S_IRGRP
    | _FileMode.S_IXGRP
    | _FileMode.S_IROTH
    | _FileMode.S_IXOTH
)


def single_file() -> MbdbRecord:
    # Shape: ConcreteFile-like, mode S_IFREG | DEFAULT, RootDomain,
    # "Library/Preferences/temp", inode 0x0102030405060708,
    # uid/gid 33, mtime/atime/ctime 0, size 0, flags 4, no properties,
    # hash = sha1(b"") (20 bytes).
    return MbdbRecord(
        domain="RootDomain",
        filename="Library/Preferences/temp",
        link="",
        hash=sha1(b"").digest(),
        key=b"",
        mode=DEFAULT_MODE | _FileMode.S_IFREG,
        inode=0x0102030405060708,
        user_id=33,
        group_id=33,
        mtime=0,
        atime=0,
        ctime=0,
        size=0,
        flags=4,
        properties=[],
    )


def with_properties() -> MbdbRecord:
    # Shape: Directory-like, mode S_IFDIR | DEFAULT,
    # SysContainerDomain-/example/path, empty filename and link,
    # inode 0, uid/gid 501, mtime/atime/ctime 0, size 0, flags 4,
    # properties [("foo","bar"),("key","value")].
    return MbdbRecord(
        domain="SysContainerDomain-/example/path",
        filename="",
        link="",
        hash=b"",
        key=b"",
        mode=DEFAULT_MODE | _FileMode.S_IFDIR,
        inode=0,
        user_id=501,
        group_id=501,
        mtime=0,
        atime=0,
        ctime=0,
        size=0,
        flags=4,
        properties=[("foo", "bar"), ("key", "value")],
    )


def main() -> None:
    here = os.path.dirname(os.path.abspath(__file__))
    for name, rec in (
        ("single_file", single_file()),
        ("with_properties", with_properties()),
    ):
        bytes_out = Mbdb(records=[rec]).to_bytes()
        out_path = os.path.join(here, f"{name}.mbdb")
        with open(out_path, "wb") as f:
            f.write(bytes_out)
        print(f"wrote {out_path} ({len(bytes_out)} bytes)")


if __name__ == "__main__":
    main()
