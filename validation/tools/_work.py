"""Shared paths for the validation tools.

Everything that is downloaded or generated lives in a work directory, kept out
of the repository: `$SHAKER_WORK` (default `~/shaker_work`) holds
  bundle/    the Shaker CSL scripts with their `csl_load` lines removed (CRTC 0;
             bundle_c1..4/ for the other types)
  ref/ams/   the AMSpiriT reference screenshots of the Shaker site
  tests.json the site's list of tests (/api/tests)
  accc.txt   `pdftotext -layout ACCC1.9-EN.pdf` (optional, for grepping the doc)
"""
import os
import pathlib

REPO = pathlib.Path(__file__).resolve().parents[2]
WORK = pathlib.Path(os.environ.get("SHAKER_WORK", os.path.expanduser("~/shaker_work")))
BUNDLE = WORK / os.environ.get("BUNDLE_DIR", "bundle")
REFS = WORK / "ref" / "ams"
TESTS = WORK / "tests.json"
SITE = "https://shaker.logonsystem.eu"
CRTCS = range(5)


def bundle(crtc):
    """The scripts playing one CRTC type."""
    return WORK / ("bundle" if crtc == 0 else f"bundle_c{crtc}")


def screens(test):
    """The screens of a test of the site's list: (name, crtc, subtest)."""
    for sub in test["subtests"]:
        folder = sub.get("subfolder")
        for crtc in sub["crtcs"]:
            yield f"{test['id']}_CRTC{crtc}_" + (f"{folder}_" if folder else "") + sub["subTest"], crtc, sub


def one_per_line(picture):
    """A picture's rows (array) with one row per CPC line: bemu's captures and the references
    have each line twice, older captures once."""
    return picture[0::2] if len(picture) > 300 else picture
