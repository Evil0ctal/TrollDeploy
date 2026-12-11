# MBDB byte-golden fixtures

Files in this directory are the byte-exact output of upstream
`sparserestore/mbdb.py` (JJTech0130/TrollRestore, MIT-licensed) when
driven with two canonical `MbdbRecord` inputs. The Rust encoder in
`crates/trolldeploy-core/src/backup/mbdb.rs` is byte-compared against
these fixtures by `tests/mbdb_golden.rs`.

## Files

| File | Purpose | Size |
|---|---|---|
| `single_file.mbdb` | One `ConcreteFile`-shaped record (REG mode, RootDomain, `Library/Preferences/temp`, inode `0x0102030405060708`, uid/gid 33, times 0, size 0, flags 4, hash = `sha1(b"")`). | 110 bytes |
| `with_properties.mbdb` | One `Directory`-shaped record (DIR mode, `SysContainerDomain-/example/path`, empty filename, uid/gid 501, times 0, flags 4) carrying two properties `("foo","bar")` and `("key","value")`. | 110 bytes |
| `generate.py` | Reproducibility script. Run only if the fixtures ever need to be regenerated; not a build step. |
| `upstream_mbdb.py` | Vendored upstream encoder (MIT, attribution in header), used by `generate.py`. |

## How to regenerate

```sh
cd crates/trolldeploy-core/tests/fixtures/mbdb
python3 -I generate.py
```

The output must be byte-identical to the committed files; otherwise either
upstream's format changed or the inputs in `generate.py` drifted. Investigate
before accepting a new fixture.

## Why we vendor upstream's encoder

Upstream's `sparserestore/__init__.py` unconditionally imports
`pymobiledevice3`, which is a large transitive dependency we deliberately
do not want in this project's build. Taking only `mbdb.py` lets us keep
reproducibility without pulling in the full Python stack.
