# Making a release

bemu is built with [cpclib](https://github.com/cpcsdk/rust.cpclib): release cpclib first if it has
to be.

1. Write the version everywhere: `tools/version.py 1.2.3-rc1` for a release candidate, then
   `tools/version.py 1.2.3`.
2. Put the full hash of the cpclib commit to build with in `cpclib.commit`. Only the tags use it:
   the builds of master and of the pull requests take cpclib's last commit.
3. Say what changed in `CHANGELOG.md`, under `## 1.2.3`: it is the text of the release's page, and of
   its candidates'.
4. Merge that into master, and wait for its CI.
5. Tag the commit and push the tag: `git tag v1.2.3-rc1 && git push origin v1.2.3-rc1`.

The CI refuses a tag that is not the version, or that `CHANGELOG.md` does not know. It publishes
the release once every job passed, tests included; a `-rc` one as a pre-release. `SOURCE.txt`, in
each archive, and the release's page name the two commits the files were built from.
