# The validation pipelines. See tools/README.md.
#   Shaker (CRTC 0-4): references, emulator run, comparison page.
#   CLAUDESTRAD (real CPC photos): test discs replayed when needed, comparison page.
#
#   make shaker (or make)   Shaker, everything: references, build, run, report, opened
#   make claudestrad        CLAUDESTRAD, everything that is out of date, opened
#   make MODULES=A CRTCS=1  the same, one module on one CRTC (about 8 minutes)
#   make help               the other targets

MODULES   ?= A B C D
CRTCS     ?= 0 1 2 3 4
# of `make shaker-one`
CRTC      ?= 0
THRESHOLD ?= 1
# of `make shaker-real`: the run's tag in res_<module>_<TAG><crtc>
TAG       ?= cur
SHAKER_WORK ?= $(HOME)/shaker_work
export SHAKER_WORK

TOOLS   := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))tools)
# The python tools run in the `shaker` conda env (`make py-env` creates it):
# PYTHON is its interpreter whatever env is active, and PYTHONNOUSERSITE
# keeps a stray `pip install --user` from shadowing the env's packages.
CONDA_ENV ?= shaker
CONDA_BASE := $(shell conda info --base 2>/dev/null)
PYTHON     := $(CONDA_BASE)/envs/$(CONDA_ENV)/bin/python3
export PYTHONNOUSERSITE := 1
REPORT  := $(SHAKER_WORK)/report/index.html
# the last run of the working tree
RESULTS ?= $(SHAKER_WORK)/results
OPEN    := $(if $(filter Darwin,$(shell uname)),open,xdg-open)
BASE    ?= master

# CLAUDESTRAD
ROOT      := $(abspath $(TOOLS)/../..)
CPCLIB    := $(abspath $(ROOT)/../rust.cpcdemotools)
OCR       := $(CPCLIB)/target/release/examples/ocr_dump
CL_SHOTS  := $(ROOT)/target/claudestrad
CL_REPORT := $(ROOT)/target/claudestrad_report/index.html
CL_STAMP  := $(CL_SHOTS)/.played
CL_LOG    := $(CL_SHOTS)/run.log
# what the screens depend on: the emulator, the tests, the ROMs and the test discs
CL_SOURCES = $(shell find $(ROOT)/crates $(ROOT)/src $(ROOT)/roms $(ROOT)/tests/claudestrad.rs \
	$(ROOT)/tests/common $(ROOT)/tests/fixtures/claudestrad/disks $(ROOT)/Cargo.toml \
	-name target -prune -o -type f \( -name '*.rs' -o -name Cargo.toml -o -iname '*.rom' -o -iname '*.dsk' \) -print)
# plays the tests whose name contains $(1) (all of them if empty); a case that differs does not
# stop the pipeline, a build that fails does
cl_play = mkdir -p $(CL_SHOTS); \
	echo "playing the CLAUDESTRAD discs (all of them: about 10 minutes), log in $(CL_LOG)"; \
	cd $(ROOT) && : > $(CL_LOG) && \
	names=$$(cargo test --release --all-features --test it claudestrad:: -- --list --include-ignored 2>> $(CL_LOG) \
		| sed -n 's/: test$$//p' | grep -F -- '$(1)') && \
	cargo test --release --all-features --test it -- --include-ignored --exact $$names >> $(CL_LOG) 2>&1; \
	grep -q '^test result' $(CL_LOG) || { tail -30 $(CL_LOG); exit 1; }; \
	grep -E '^test .* FAILED|^test result' $(CL_LOG)

.PHONY: all help clean py-env shaker shaker-deps shaker-refs shaker-run shaker-report shaker-list shaker-open \
	shaker-side shaker-one shaker-regress shaker-clean shaker-real shaker-real-fetch shaker-real-links \
	claudestrad claudestrad-run claudestrad-report claudestrad-open claudestrad-deps claudestrad-clean

all: shaker

shaker: shaker-run shaker-open

help:
	@echo "make py-env                              create the 'shaker' conda env (python 3.13, opencv, numpy, Pillow)"
	@echo "make shaker (or just make)               build, play all CRTCs, compare, open the page"
	@echo "make shaker-refs                         (re)fetch the references and refresh the scripts"
	@echo "make shaker-run                          build, play, write the report (does not open it)"
	@echo "make shaker-report [THRESHOLD=1]         rewrite the page from the last run, play nothing"
	@echo "make shaker-list                         the same comparison, as text, worst first"
	@echo "make shaker-open                         open the report"
	@echo "make shaker-side TEST=AT_CRTC0_F         one screen: ours | reference"
	@echo "make shaker-one MODULE=A KEY=O CRTC=1    play and compare one menu entry (about a minute)"
	@echo "make shaker-regress [BASE=master]        working tree against another version"
	@echo "make shaker-real-fetch                   download the real CPC photos into ref/real"
	@echo "make shaker-real [TAG=cur]               score the last regress run against the real CPC photos"
	@echo "make claudestrad                         CLAUDESTRAD: replay if anything changed, write and open the page"
	@echo "make claudestrad CASE=plus               replay only the cases whose name contains CASE, then the page"
	@echo "make claudestrad-run                     replay everything, changed or not"
	@echo "make claudestrad-report                  rewrite the page from the last screens, play nothing"
	@echo "make claudestrad-open                    open the page"
	@echo "make clean                               delete the reports and the runs (keeps the references)"
	@echo "make shaker-clean, claudestrad-clean     the same, one of the two"
	@echo "Variables: MODULES (A B C D E), CRTCS (0 1 2 3 4), THRESHOLD, TAG (cur), RESULTS, SHAKER_WORK ($(SHAKER_WORK)), CONDA_ENV ($(CONDA_ENV))"

# the tools' env: created once, then the packages installed if missing
# (opencv is for real_compare.py, the rest for every other tool)
py-env:
	@command -v conda >/dev/null || { echo "missing conda: install miniconda (the tools run in the '$(CONDA_ENV)' env)"; exit 1; }
	@test -x "$(PYTHON)" || conda create -y -n $(CONDA_ENV) python=3.13 pip
	@"$(PYTHON)" -c "import cv2, numpy, PIL" 2>/dev/null || "$(PYTHON)" -m pip install opencv-python-headless numpy Pillow

shaker-deps: py-env

shaker-refs: shaker-deps
	$(PYTHON) $(TOOLS)/setup_shaker_work.py

# shaker_report.py fetches the references the first time
shaker-run: shaker-deps
	$(PYTHON) $(TOOLS)/shaker_report.py --modules $(MODULES) --crtcs $(CRTCS) --threshold $(THRESHOLD)

shaker-report: shaker-deps
	@test -d $(RESULTS) || { echo "no run in $(RESULTS): make shaker-run"; exit 1; }
	$(PYTHON) $(TOOLS)/shaker_report.py --results $(RESULTS) --threshold $(THRESHOLD)

shaker-list: shaker-deps
	@for c in $(CRTCS); do echo "== CRTC $$c"; \
		CRTC=$$c $(PYTHON) $(TOOLS)/shaker_compare.py $(RESULTS) 1000; done

shaker-open:
	$(OPEN) $(REPORT)

shaker-side: shaker-deps
	@test -n "$(TEST)" || { echo "usage: make shaker-side TEST=AT_CRTC0_F"; exit 1; }
	@ours=$$(find $(RESULTS) -name '$(TEST).png' | head -1); \
		test -n "$$ours" || { echo "no capture of $(TEST) in $(RESULTS)"; exit 1; }; \
		cd $(SHAKER_WORK) && $(PYTHON) $(TOOLS)/shaker_side.py "$(TEST):$$ours" && $(OPEN) side.png

shaker-one: shaker-deps
	@test -n "$(MODULE)" -a -n "$(KEY)" || { echo "usage: make shaker-one MODULE=A KEY=O"; exit 1; }
	$(PYTHON) $(TOOLS)/setup_shaker_work.py
	PATH="$(CONDA_BASE)/envs/$(CONDA_ENV)/bin:$$PATH" CRTC=$(CRTC) BUNDLE_DIR=$(if $(filter 0,$(CRTC)),bundle,bundle_c$(CRTC)) \
		$(TOOLS)/shaker_one.sh $(MODULE) '$(KEY)' crtc$(CRTC)

shaker-regress: shaker-deps
	$(PYTHON) $(TOOLS)/shaker_test.py --base $(BASE) --modules $(MODULES) --crtcs $(CRTCS)

# real_compare.py scores our screens against photos of a real CPC (needs opencv, in the env)
shaker-real-fetch: shaker-deps
	$(PYTHON) $(TOOLS)/real_compare.py --fetch

# res_<module>_<TAG><crtc> -> regress/worktree/crtc<crtc>, where the last
# `make shaker-regress` left the screens real_compare.py knows how to find
shaker-real-links:
	@for c in $(CRTCS); do \
		test -d $(SHAKER_WORK)/regress/worktree/crtc$$c || { echo "no screens in $(SHAKER_WORK)/regress/worktree/crtc$$c: make shaker-regress first"; exit 1; }; \
		for m in $(MODULES); do ln -sfn regress/worktree/crtc$$c $(SHAKER_WORK)/res_$${m}_$(TAG)$$c; done; \
	done

shaker-real: shaker-deps shaker-real-links shaker-real-fetch
	$(PYTHON) $(TOOLS)/real_compare.py --all $(TAG)

clean: shaker-clean claudestrad-clean

shaker-clean:
	rm -rf $(SHAKER_WORK)/report $(SHAKER_WORK)/results $(SHAKER_WORK)/results.new $(SHAKER_WORK)/regress/worktree

# ---- CLAUDESTRAD ----

claudestrad-deps: py-env
	@command -v ffmpeg >/dev/null || { echo "missing ffmpeg (it reads the AVIF photos): brew install ffmpeg"; exit 1; }

# cpclib's text reader, in the sibling checkout
$(OCR):
	cd $(CPCLIB) && cargo build --release -p cpclib-ocr --example ocr_dump

$(CL_STAMP): $(CL_SOURCES)
	@$(call cl_play,)
	@touch $@

ifeq ($(CASE),)
claudestrad: claudestrad-deps $(CL_STAMP) claudestrad-report claudestrad-open
else
# a part only: the stamp stays as it is, the other screens are those of the last full run
claudestrad: claudestrad-deps
	@$(call cl_play,$(shell echo '$(CASE)' | tr A-Z a-z))
	@$(MAKE) --no-print-directory claudestrad-report claudestrad-open
endif

claudestrad-run: claudestrad-deps
	@rm -f $(CL_STAMP)
	@$(MAKE) --no-print-directory $(CL_STAMP) claudestrad-report

claudestrad-report: claudestrad-deps $(OCR)
	@test -d $(CL_SHOTS) || { echo "no screens in $(CL_SHOTS): make claudestrad"; exit 1; }
	$(PYTHON) $(ROOT)/tools/claudestrad_report.py

claudestrad-open:
	$(OPEN) $(CL_REPORT)

claudestrad-clean:
	rm -rf $(CL_SHOTS) $(dir $(CL_REPORT))
