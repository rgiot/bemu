# The Shaker pipeline (CRTC 0-4): references, emulator run, comparison. See tools/README.md.
#
#   make                    everything: references, build, run, report, opened
#   make MODULES=A CRTCS=1  the same, one module on one CRTC (about 8 minutes)
#   make help               the other targets

MODULES   ?= A B C D
CRTCS     ?= 0 1 2 3 4
# of `make one`
CRTC      ?= 0
THRESHOLD ?= 1
SHAKER_WORK ?= $(HOME)/shaker_work
export SHAKER_WORK

TOOLS   := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))tools)
REPORT  := $(SHAKER_WORK)/report/index.html
# the last run of the working tree
RESULTS ?= $(SHAKER_WORK)/results
OPEN    := $(if $(filter Darwin,$(shell uname)),open,xdg-open)
BASE    ?= master

.PHONY: all help deps refs run report list open side one regress clean

all: run open

help:
	@echo "make                        build, play all CRTCs, compare, open the page"
	@echo "make refs                   (re)fetch the references and refresh the scripts"
	@echo "make run                    build, play, write the report (does not open it)"
	@echo "make report [THRESHOLD=1]   rewrite the page from the last run, play nothing"
	@echo "make list                   the same comparison, as text, worst first"
	@echo "make open                   open the report"
	@echo "make side TEST=AT_CRTC0_F   one screen: ours | reference"
	@echo "make one MODULE=A KEY=O CRTC=1  play and compare one menu entry (about a minute)"
	@echo "make regress [BASE=master]  working tree against another version"
	@echo "make clean                  delete the report and the runs (keeps the references)"
	@echo "Variables: MODULES (A B C D E), CRTCS (0 1 2 3 4), THRESHOLD, RESULTS, SHAKER_WORK ($(SHAKER_WORK))"

deps:
	@python3 -c "import numpy, PIL" 2>/dev/null || \
		{ echo "missing python packages: python3 -m pip install numpy Pillow"; exit 1; }

refs: deps
	$(TOOLS)/setup_shaker_work.py

# shaker_report.py fetches the references the first time
run: deps
	$(TOOLS)/shaker_report.py --modules $(MODULES) --crtcs $(CRTCS) --threshold $(THRESHOLD)

report: deps
	@test -d $(RESULTS) || { echo "no run in $(RESULTS): make run"; exit 1; }
	$(TOOLS)/shaker_report.py --results $(RESULTS) --threshold $(THRESHOLD)

list: deps
	@for c in $(CRTCS); do echo "== CRTC $$c"; \
		CRTC=$$c $(TOOLS)/shaker_compare.py $(RESULTS) 1000; done

open:
	$(OPEN) $(REPORT)

side: deps
	@test -n "$(TEST)" || { echo "usage: make side TEST=AT_CRTC0_F"; exit 1; }
	@ours=$$(find $(RESULTS) -name '$(TEST).png' | head -1); \
		test -n "$$ours" || { echo "no capture of $(TEST) in $(RESULTS)"; exit 1; }; \
		cd $(SHAKER_WORK) && $(TOOLS)/shaker_side.py "$(TEST):$$ours" && $(OPEN) side.png

one: deps
	@test -n "$(MODULE)" -a -n "$(KEY)" || { echo "usage: make one MODULE=A KEY=O"; exit 1; }
	$(TOOLS)/setup_shaker_work.py
	CRTC=$(CRTC) BUNDLE_DIR=$(if $(filter 0,$(CRTC)),bundle,bundle_c$(CRTC)) \
		$(TOOLS)/shaker_one.sh $(MODULE) '$(KEY)' crtc$(CRTC)

regress: deps
	$(TOOLS)/shaker_test.py --base $(BASE) --modules $(MODULES) --crtcs $(CRTCS)

clean:
	rm -rf $(SHAKER_WORK)/report $(SHAKER_WORK)/results $(SHAKER_WORK)/regress/worktree
