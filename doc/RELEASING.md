# Making a release

bemu is built with [cpclib](https://github.com/cpcsdk/rust.cpclib), taken from crates.io: release
cpclib first if bemu needs what is not published yet.

1. Write the version everywhere: `tools/version.py 1.2.3-rc1` for a release candidate, then
   `tools/version.py 1.2.3`.
2. For another version of cpclib: `tools/version.py --cpclib 0.12.1` asks for it in every
   `Cargo.toml` and writes the four lock files, which are what a release is built with. Then run
   `tools/firmware_names.py` and `tools/licenses.py`, which follow it.
3. Say what changed in `CHANGELOG.md`, under `## 1.2.3`: it is the text of the release's page, and of
   its candidates'.
4. Merge that into master, and wait for its CI.
5. Tag the commit and push the tag: `git tag v1.2.3-rc1 && git push origin v1.2.3-rc1`.

The CI refuses a tag that is not the version, or that `CHANGELOG.md` does not know. It publishes
the release once every job passed, tests included; a `-rc` one as a pre-release. `SOURCE.txt`, in
each archive, and the release's page name bemu's commit and cpclib's version the files were built from.

## On crates.io

bemu's crates are published there too, the program (`cargo install bemu`) and those it is made
of, all at the version of the release.

1. Once the release is out, check its tag out: `git checkout v1.2.3`.
2. `tools/publish.py` lists the crates in the order to publish them, and which are there already.
3. `tools/publish.py --publish` compiles each from its package, asks, and publishes what is missing.

A version published there stays for good. crates.io takes one new crate every ten minutes after the
first five: the tool waits, and it can be stopped and started again. The CI builds every crate from its
package at each run (`cargo package --workspace`), so that a file a crate reads outside its folder,
or a dependency that is not published, is seen before a release.

The ROMs are in one crate, `bemu-roms`, whose licence file is `NOTICE.md`: the others are under
bemu's own licence. The web package, the Android app and the libretro core are not published there.

## The logo

`assets/icon.png` is the only picture; what the systems want is made from it. For another logo:

```sh
python3 tools/icons.py new-logo.png   # any size from 256 pixels (1024 is best), its background transparent
```

then commit all it writes (the programs' icons, the Android launcher's and its colour, the pages', the About window's).
CI's `tools/icons.py --check` fails when one of them is not the logo's.
