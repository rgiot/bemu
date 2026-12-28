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
