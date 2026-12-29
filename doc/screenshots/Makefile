# The pictures of the README, taken headless by bemu itself, through its CTM monitor.
#
#   make -C doc/screenshots            retakes them when the version in Cargo.toml has changed
#                                      (and takes the missing ones)
#   make -C doc/screenshots force      retakes all of them (an emulation fix without a new version)
#   make -C doc/screenshots -j4        several at once
#
# Needs cargo, ffmpeg and img2webp (the webp package of Homebrew or apt). The discs and the
# cartridges are those of validation/. The animation's frames take 1.5 GB in target/screenshots.

ROOT := ../..
BEMU := $(ROOT)/target/release/bemu
LINK := $(ROOT)/target/release/examples/link
V    := $(ROOT)/validation
D    := $(V)/demos
TMP  := $(ROOT)/target/screenshots
FFMPEG := ffmpeg -y -loglevel error
comma := ,
VERSION_NOW := $(shell sed -n 's/^version *= *"\(.*\)"/\1/p' $(ROOT)/Cargo.toml | head -1)

BATMAN := --dsk "$(D)/batman/batman_forever.zip\#Batman Forever (One disk version).dsk" \
          --drive-a 3.5 --type 'RUN"DISC"\n\(WAIT 8) '
REWIRED := --model 6128plus --dsk $(D)/rewired/RE-WIRED.zip --type '\(WAIT 2)RUN"RE-WIRED"\n'
# space after the text of its loader
DELIRIUM := --model 6128plus --dsk $(D)/delirium_tremens/delirium_tremens.dsk \
            --type '\(WAIT 2)RUN"-DELIR+"\n\(WAIT 8) '
SONIC := --cart "$(V)/games/sonic/Sonic the Hedgehog (UK) (64K) (2025) [Original].cpr"
BATMOVIE := --cart "$(V)/games/Batman - The Movie (1990)(Ocean).zip" \
            --type '\(WAIT 8)1\(WAIT 3) \(WAIT 3) '
# space leads to the second part, space again to the last one
OC4LAST := --dsk $(D)/oc4/oc4.dsk --type 'RUN"-OSC4"\n\(WAIT 40) \(WAIT 70) '
# the file name has a quote; the menu's 1 is Eliot's part (CPC+), 2 Rainbird's
SP97 := a$$="-SP"+CHR$$(39)+"97":RUN a$$\n
# the interlude (1), its maze (space), the window to centre (space), the title (space)
SP97ELIOT := --model 6128plus --dsk $(D)/sp97/sp97.dsk \
             --type '\(WAIT 2)$(SP97)\(WAIT 5)1\(WAIT 28)1\(WAIT 15) \(WAIT 6) \(WAIT 12) '
SP97RAINBIRD := --dsk $(D)/sp97/sp97.dsk --type '$(SP97)\(WAIT 5)2'
# SymbOS from an M4's card, where its installation is (the wallpaper, the applications). It is not
# part of bemu: downloaded from symbos.de once, as Machine > ROMs > SymbOS does
SYMCARD := $(TMP)/symbos-card
SYMURL := http://www.symbos.de/download/20250131-V40
SYMBOS := --m4 $(SYMCARD) --ram 576 --rom 2=inner://symbos-a --rom 3=inner://symbos-b \
          --rom 4=inner://symbos-c --rom 8=inner://symbos-d --type '|SYM\n' --type-at 8
# UniDOS on a Nova and an Albireo, whose USB key is a folder (examples/unidos.sh)
UNIDOS := --nova $(TMP)/nova.bin --albireo $(TMP)/usb --rom 1=inner://unidos-nova \
          --rom 7=inner://unidos --rom 14=inner://unitools --rom 15=inner://amsdos \
          --rom 27=inner://unidos-albireo --type 'cat\n' --type-at 8

# one picture of HBL in three renderings, another at the three precisions (see below)
RENDERINGS := hbl-raw.png hbl-lcd.png hbl-ctm.png
PRECISIONS := precision-ga.png precision-nop.png precision-auto.png

SHOTS := hbl.webp amazing.jpg dsc4.jpg oc4-last.jpg ghostnop.jpg batman-dots.jpg stillrising.jpg \
         fromscratch.jpg camembert4.jpg madness.jpg rhino.jpg skoh.jpg dtc.jpg wcw.jpg \
         sp97-eliot.jpg sp97-rainbird.jpg eerie.jpg rewired.jpg batman-movie.jpg sonic.jpg crtc3.jpg \
         delirium-tremens.jpg \
         symbos.jpg unidos.jpg orgams.jpg crt-green.jpg overlay.jpg \
         link-shoulder-dash.jpg link-power-tetris.jpg \
         $(RENDERINGS) $(PRECISIONS)

# $(call run,options,first picture at (s),end (s),how often,display,folder of the frames)
run = mkdir -p $(6) && \
      $(BEMU) $(1) --screenshot $(6) --from $(2) --seconds $(3) --every $(4) --display $(5) \
      > $(6).log 2>&1
# $(call shot,options,at (s)[,monitor]): one picture, a CTM unless said, 1440x1088 scaled down
shot = $(call run,$(1),$(2),$$(($(2)+1)),5,$(or $(3),ctm),$(TMP)/$@) && \
       $(FFMPEG) -i $(TMP)/$@/frame_0000.png -vf scale=800:-2:flags=lanczos -q:v 3 $@

.PHONY: all force precisions-checked FORCE
all: $(SHOTS) precisions-checked

force:
	rm -f $(SHOTS) $(TMP)/.built
	$(MAKE) all

# VERSION is written only when it differs, which makes every picture out of date
VERSION: FORCE
	@echo '$(VERSION_NOW)' | cmp -s - $@ || echo '$(VERSION_NOW)' > $@
FORCE:

# a new version retakes them all; the build is order-only, so that a cargo clean does not
$(SHOTS): VERSION | $(TMP)/.built

$(TMP)/.built: VERSION
	cd $(ROOT) && cargo build --release --bins --example link
	@mkdir -p $(TMP) && touch $@

# HBL, from the first sprite of its logo to the picture's fade out, 25 pictures a second.
# An animated WebP: a GIF of a CRT's picture is 15 times larger.
HBL := $(TMP)/hbl-38-95
hbl.webp:
	$(call run,--dsk $(D)/hbl/HBL.DSK --type 'RUN"HBL"\n',38,95,2f,ctm,$(HBL))
	mkdir -p $(HBL)-small
	$(FFMPEG) -pattern_type glob -i '$(HBL)/*.png' -vf scale=768:-2:flags=lanczos $(HBL)-small/%05d.png
	img2webp -loop 0 -lossy -q 70 -d 40 $(HBL)-small/*.png -o $@ > /dev/null

# HBL's three letters in a row, 59.2 s after RUN"HBL", in three renderings: the band of the
# letters, lossless (the flat panel's grey line in the HSYNC's black is one sample wide). A
# picture every 16 frames from 56 s, the eleventh kept: a flat panel is black for its first
# 2.4 s, which it counts on the pictures it is given.
HBLRUN := --dsk $(D)/hbl/HBL.DSK --type 'RUN"HBL"\n'
# $(call band,rendering,crop and scale)
band = $(call run,$(HBLRUN),56,60,16f,$(1),$(TMP)/$@) && \
       $(FFMPEG) -i $(TMP)/$@/frame_0010.png -vf $(2) $@
hbl-raw.png:
	$(call band,raw,crop=768:100:0:70$(comma)scale=768:200:flags=neighbor)
hbl-lcd.png:
	$(call band,lcd,crop=768:200:0:190)
hbl-ctm.png:
	$(call band,ctm,crop=1440:380:0:340$(comma)scale=768:-2:flags=lanczos)

# The same intro at 74 s, on a CRTC 1 and a Gate Array 40007, stepped at each precision
# (doc/MANUAL.md, Precision), raw: the whole screen, and under it the part framed on it, six times
# its size. Its three bars are where a mode is taken while a byte is in the Gate Array's shift
# register.
FRAME := t=2:color=white
DETAIL := [0]scale=768:544:flags=neighbor,split[all][part];\
 [part]crop=128:88:460:142,scale=768:528:flags=neighbor,drawbox=$(FRAME)[part];\
 [all]drawbox=x=458:y=140:w=132:h=92:$(FRAME),pad=768:1080[all];[all][part]overlay=0:552
precision-%.png:
	$(call run,$(HBLRUN) --crtc 1 --ga 40007 --precision $*,74,75,5,raw,$(TMP)/$@)
	$(FFMPEG) -i $(TMP)/$@/frame_0000.png -filter_complex "$(DETAIL)" $@
# What the README says of them: auto shows the picture of ga, nop another one.
precisions-checked: $(PRECISIONS)
	cmp precision-ga.png precision-auto.png
	! cmp -s precision-ga.png precision-nop.png

amazing.jpg:
	$(call shot,--dsk $(D)/amazing/amazing.dsk --type 'RUN"AMAZING"\n',48)
dsc4.jpg:
	$(call shot,--dsk $(D)/dsc4/dsc4.dsk --type 'RUN"-DSC4"\n',60)
oc4-last.jpg:
	$(call shot,$(OC4LAST),172)
ghostnop.jpg:
	$(call shot,--dsk $(D)/ghostnop/ghostnop.dsk --type 'RUN"GHOSTNOP"\n',77)
batman-dots.jpg:
	$(call shot,$(BATMAN),142)
stillrising.jpg:
	$(call shot,--crtc 1 --dsk $(D)/stillrising/stillrising.dsk --type 'RUN"-RISING"\n',240)
fromscratch.jpg:
	$(call shot,--crtc 1 --dsk $(D)/fromscratch/fromscratch.dsk --type 'RUN"-SCRATCH"\n',105)
camembert4.jpg:
	$(call shot,--crtc 1 --dsk $(D)/camenbert4/camenbert4.dsk --type 'RUN"-CAMENB4"\n',53)
madness.jpg:
	$(call shot,--crtc 1 --dsk $(D)/madness/madness.dsk --type 'RUN"MADNESS"\n',43)
rhino.jpg:
	$(call shot,--crtc 1 --dsk $(V)/rhino_mdr.dsk --type 'RUN"-RHINO"\n\(WAIT 22) ',31)
# the main part, after the key press
skoh.jpg:
	$(call shot,--dsk $(D)/skoh/skoh.dsk --type 'RUN"S&KOH"\n\(WAIT 23) ',144)
dtc.jpg:
	$(call shot,--dsk $(D)/dtc/dtc.dsk --type 'RUN"-DTC"\n',55)
wcw.jpg:
	$(call shot,--dsk $(D)/wcw/wcw.dsk --type 'RUN"-WACWE!"\n\(WAIT 54) ',106)
sp97-eliot.jpg:
	$(call shot,$(SP97ELIOT),107)
sp97-rainbird.jpg:
	$(call shot,$(SP97RAINBIRD),48)
eerie.jpg:
	$(call shot,--cart $(D)/eerie_forest_logon_system_2017_.zip,102)
rewired.jpg:
	$(call shot,$(REWIRED),50)
# its columns and its background, both waving
delirium-tremens.jpg:
	$(call shot,$(DELIRIUM),36)
batman-movie.jpg:
	$(call shot,$(BATMOVIE),18)
sonic.jpg:
	$(call shot,$(SONIC),30)
# the golden face and its sprites
crtc3.jpg:
	$(call shot,--cart $(D)/crtc3/crtc3.cpr,80)
$(TMP)/%.zip:
	@mkdir -p $(TMP)
	curl -fsSL -o $@.part $(SYMURL)/$*.zip && mv $@.part $@
symbos.jpg: | $(TMP)/symbos-cpc40.zip $(TMP)/SymbOS-40-MassStorageCompletion.zip
	mkdir -p $(SYMCARD)
	unzip -q -o -j $(TMP)/symbos-cpc40.zip SymbOS-CPC40-MassStorage.zip -d $(TMP)
	unzip -q -o $(TMP)/SymbOS-CPC40-MassStorage.zip -d $(SYMCARD)
	unzip -q -o $(TMP)/SymbOS-40-MassStorageCompletion.zip -d $(SYMCARD)
	$(call shot,$(SYMBOS),30)
unidos.jpg:
	mkdir -p $(TMP)/usb/DEMOS $(TMP)/usb/GAMES
	printf 5 > '$(TMP)/usb/#BOOT.CFG'
	cp $(D)/dtc/dtc.dsk $(TMP)/usb/DTC.DSK
	$(call shot,$(UNIDOS),15)
orgams.jpg:
	$(call shot,--orgams --type '|ORGAMS\n',12)
crt-green.jpg:
	$(call shot,--type 'MODE 1:PRINT "Hello from bemu!"\nFOR i=1 TO 10:PRINT i*i;:NEXT\n',11,gt65)
overlay.jpg:
	$(call shot,--dsk $(D)/dtc/dtc.dsk --type 'RUN"-DTC"\n' --overlay,55)

# Two CPCs linked by their printer ports (examples/link.rs), side by side
# $(call linked,link,disc,steps): the steps end with shot:cpc
linked = $(LINK) --link $(1) --disc $(V)/link/$(2) --display ctm --shots $(TMP)/$@ $(3) > /dev/null && \
         $(FFMPEG) -i $(TMP)/$@/cpc_0.png -i $(TMP)/$@/cpc_1.png -filter_complex \
         "[0]scale=800:-2:flags=lanczos,pad=816:ih[a];[1]scale=800:-2:flags=lanczos[b];[a][b]hstack" -q:v 3 $@
# (a draw where the two dashers start near each other: they walk until each CPC shows both)
link-shoulder-dash.jpg:
	$(call linked,vn96,shoulder_dash.dsk,--seed 3 'type:RUN"SD\n' alone:6000 type:1 alone:20000 on 0:A 1:B \
	  all:Return wait:2000 0:Space wait:6000 0:Right:700 1:Down:250 1:Left:500 0:Up:300 wait:300 shot:cpc)
link-power-tetris.jpg:
	$(call linked,cable,power_tetris.dsk,'type:RUN"PT\n' alone:6000 type:F alone:16000 \
	  all:Joy0Down all:Joy0Down all:Joy0Down all:Joy0Fire2 wait:1500 1:Joy0Down all:Joy0Fire2 wait:1500 \
	  all:Joy0Fire2 wait:1500 0:Joy0Fire2 wait:1500 1:Joy0Fire2 wait:5000 shot:cpc)
