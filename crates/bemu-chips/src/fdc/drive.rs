//! The drives of the chip: their kinds, the discs in them, the devices in place of them.

use super::*;

/// The kind of drive a unit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DriveKind {
    /// A CPC 3" drive (the 664/6128's, the DDI-1's FD-1): one head, about 42 tracks. The FDC's
    /// side select does not reach a head: which side of the disc is read is the side the user
    /// put up (see [`Fdc::flip_disc`]).
    #[default]
    ThreeInch,
    /// A double-sided 3.5" drive: two heads, the FDC's side select chooses one, 80 tracks and more.
    ThreeAndHalfInch,
    /// A Gotek (a USB floppy emulator in place of a drive): double sided like a 3.5" drive, 84
    /// tracks, and no mechanics: its head steps and settles at once.
    Gotek,
}

impl DriveKind {
    /// The last cylinder the head can reach.
    pub(crate) fn max_track(self) -> u8 {
        match self {
            DriveKind::ThreeInch => 42,
            DriveKind::ThreeAndHalfInch => 82,
            DriveKind::Gotek => 84,
        }
    }

    /// The drive has two heads: the FDC selects the side.
    pub fn is_double_sided(self) -> bool {
        self != DriveKind::ThreeInch
    }

    /// The disc can be taken out and put back the other side up (a 3" drive has one head).
    pub(crate) fn can_flip(self) -> bool {
        self == DriveKind::ThreeInch
    }

    /// The side of the image the FDC's head `head` reads: on a 3" drive the side put up (`flipped`),
    /// whatever the FDC asks; on a drive with two heads the one selected.
    pub fn surface(self, flipped: bool, head: u8) -> u8 {
        match self {
            DriveKind::ThreeInch => u8::from(flipped),
            DriveKind::ThreeAndHalfInch | DriveKind::Gotek => head,
        }
    }

    /// One turn of the disc, in microseconds. The user's real 6128 turns its 3" disc in 204.7 ms,
    /// not 200: 200 turns took 2050 frames of 19.968 ms (ROTATION). The data rate is the chip's, so
    /// the track just has a longer gap.
    pub(crate) fn turn_us(self) -> u64 {
        match self {
            DriveKind::ThreeInch => TRACK_BYTES * BYTE_US * 10_233 / 10_000,
            DriveKind::ThreeAndHalfInch | DriveKind::Gotek => TRACK_BYTES * BYTE_US,
        }
    }

    /// How long the drive takes to be READY after its motor is switched on, in microseconds, when
    /// the motor was off for `off_s` seconds (None: not since the machine started). On the user's
    /// real 6128 and its 3" drive (READYTST, SPINDOWN, SPINDWN2, frames of 19.968 ms): 12 to 13
    /// frames when the motor was off for less than 0.14 s, about 22.5 when it was off for 0.24 to 3 s
    /// (the spindle still turns), 27.5 from a stop (5 s or more, and from power on: READYTST counts
    /// 27, 28 and 28); in between, a straight line. The other kinds are ready at once.
    pub(crate) fn spin_up_us(self, off_s: Option<f64>) -> u64 {
        if self != DriveKind::ThreeInch {
            return 0;
        }
        const FRAME_US: f64 = 19_968.0;
        let frames = match off_s {
            None => 27.5,
            Some(s) if s >= 5.0 => 27.5,
            Some(s) if s >= 3.0 => 22.5 + (s - 3.0) / 2.0 * 5.0,
            Some(s) if s >= 0.24 => 22.5,
            Some(s) if s >= 0.14 => 12.7 + (s - 0.14) / 0.10 * 9.8,
            Some(_) => 12.7,
        };
        (frames * FRAME_US) as u64
    }

    /// How long after its READY line the drive reads IDs and sectors: the first READ ID that works
    /// comes 31 frames after the motor on the real 6128, 3.5 frames after READY (READYTST).
    pub(crate) fn read_ready_delay_us(self) -> u64 {
        match self {
            DriveKind::ThreeInch => 70_000,
            DriveKind::ThreeAndHalfInch | DriveKind::Gotek => 0,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DriveKind::ThreeInch => "3\"",
            DriveKind::ThreeAndHalfInch => "3.5\"",
            DriveKind::Gotek => "Gotek",
        }
    }
}

impl std::str::FromStr for DriveKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        if s.eq_ignore_ascii_case("gotek") {
            return Ok(DriveKind::Gotek);
        }
        match s.trim_end_matches(['"', 'i', 'n']) {
            "3" => Ok(DriveKind::ThreeInch),
            "3.5" => Ok(DriveKind::ThreeAndHalfInch),
            _ => Err(format!(
                "{s}: a drive is 3 (3 inch), 3.5 (3.5 inch) or gotek"
            )),
        }
    }
}

/// Which drive unit a CSL `disk_insert`/an FDC command targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum FdcDrive {
    #[default]
    A,
    B,
}

impl FdcDrive {
    pub(super) fn index(self) -> usize {
        match self {
            FdcDrive::A => 0,
            FdcDrive::B => 1,
        }
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Drive {
    pub(super) kind: DriveKind,
    /// A 3" drive reads side B of the disc (the disc was flipped): its second side in the image.
    pub(super) flipped: bool,
    /// The FDC wrote to the disc since it was inserted (or saved).
    pub(super) modified: bool,
    /// The disc is not part of the chips' state: it is kept with the media (see
    /// `Fdc::restore_state`).
    #[serde(skip)]
    pub(super) disc: Option<DiscImage>,
    /// The disc's write-protect tab is open.
    #[serde(skip)]
    pub(super) protected: bool,
    /// The drive sees its disc from then on: it takes it a while after it is put in.
    pub(super) seen_from: u64,
    /// Cylinder the head is over.
    pub(super) track: u8,
    /// Index, in the track's sector list, of the sector that will pass
    /// under the head next.
    pub(super) cursor: usize,
    /// How often each sector was read, to alternate the copies of a weak
    /// sector: (head, track, index in the track).
    pub(super) reads: BTreeMap<(u8, u8, usize), usize>,
}

impl Fdc {
    /// Put a `cpclib-disc` disc in a drive (an empty drive - `None` -
    /// ejects it). Fails when the disc cannot be represented.
    pub fn insert_disk(&mut self, drive: FdcDrive, disk: Option<AnyDisc>) -> Result<(), String> {
        let image = disk.as_ref().map(DiscImage::try_from).transpose()?;
        self.insert_image(drive, image);
        Ok(())
    }

    /// Put a disc image in a drive (`None` ejects). Inserting or ejecting
    /// changes the drive's ready line, which the chip reports as an
    /// interrupt to the next Sense Interrupt Status.
    pub fn insert_image(&mut self, drive: FdcDrive, image: Option<DiscImage>) {
        let unit = drive.index();
        self.store_device_disc(drive);
        if let Some(device) = &mut self.devices[unit] {
            device.disc_replaced();
        }
        self.disc_swaps += 1;
        self.drives[unit].disc = image;
        self.drives[unit].flipped = false;
        self.drives[unit].modified = false;
        // the head stays where it was: a person changing the disc does not move it
        self.drives[unit].cursor = 0;
        self.drives[unit].reads.clear();
        self.drives[unit].protected = false;
        self.disc_changed(unit);
    }

    /// Another disc in drive `drive`, or none. The chip sees it by the READY line, which falls and rises
    /// again if the motor turns; without drive timing it is told at once. (READY falls as the disc
    /// leaves, as it does when the motor stops on the user's 6128: READYTST. The older EME-150 and
    /// EME-155 drives keep it 200 to 400 ms.)
    fn disc_changed(&mut self, drive: usize) {
        if self.timing {
            // (200 to 400 ms on a CPC's 3" drive)
            const TAKES_DISC_US: u64 = 300_000;
            self.drives[drive].seen_from = self.now_us + TAKES_DISC_US;
            self.drive_lost(drive, true);
            self.drive_answers();
        } else {
            self.drive_lost(drive, true);
            self.units[drive].pending = true;
            self.units[drive].ready = self.has_medium(drive);
        }
    }

    /// Open (`true`) or close the write-protect tab of the disc in `drive`: the FDC refuses to
    /// write on it, or to format it. Another disc comes in with its tab closed.
    pub fn set_write_protected(&mut self, drive: FdcDrive, protected: bool) {
        self.config_changes += 1;
        self.drives[drive.index()].protected = protected;
    }

    pub fn is_write_protected(&self, drive: FdcDrive) -> bool {
        self.drives[drive.index()].protected
    }

    /// The discs of the two drives change places, each modified and protected as it was.
    pub fn swap_discs(&mut self) {
        let [a, b] = [FdcDrive::A, FdcDrive::B].map(|drive| {
            let drive = &mut self.drives[drive.index()];
            (drive.disc.take(), drive.modified, drive.protected)
        });
        for (drive, (disc, modified, protected)) in [(FdcDrive::A, b), (FdcDrive::B, a)] {
            self.insert_image(drive, disc);
            self.drives[drive.index()].modified = modified;
            self.drives[drive.index()].protected = protected;
        }
    }

    /// Make a drive a 3" or a 3.5" one.
    /// (A Gotek with a key there is taken out for another kind.)
    pub fn set_drive_kind(&mut self, drive: FdcDrive, kind: DriveKind) {
        if kind != DriveKind::Gotek {
            self.unplug_device(drive);
        }
        self.config_changes += 1;
        let unit = &mut self.drives[drive.index()];
        unit.kind = kind;
        unit.track = unit.track.min(kind.max_track());
    }

    /// Put `device` in place of `drive`, a Gotek from now on; what it shows takes the disc's place.
    pub fn plug_device(&mut self, drive: FdcDrive, device: Box<dyn DriveDevice>) {
        self.unplug_device(drive);
        self.set_drive_kind(drive, DriveKind::Gotek);
        // (the disc there, written maybe, is not the device's to keep)
        self.insert_image(drive, None);
        let unit = drive.index();
        self.devices[unit] = Some(device);
        let track = self.drives[unit].track;
        self.tell_device(unit, |device| device.head_moved(track));
    }

    /// Take out the device in place of `drive`, its disc stored; an empty Gotek is left, or the
    /// disc the host had put there.
    pub fn unplug_device(&mut self, drive: FdcDrive) -> Option<Box<dyn DriveDevice>> {
        if self.devices[drive.index()].as_ref()?.keeps_disc() {
            self.insert_image(drive, None);
        }
        self.config_changes += 1;
        let device = self.devices[drive.index()].take();
        let track = &mut self.drives[drive.index()].track;
        *track = (*track).min(DriveKind::Gotek.max_track());
        device
    }

    /// The device in place of `drive`, if it is a `T`.
    pub fn device<T: DriveDevice>(&self, drive: FdcDrive) -> Option<&T> {
        self.devices[drive.index()].as_ref()?.as_any().downcast_ref()
    }

    /// Something of the host's done to the device in place of `drive`, if it is a `T` (a button
    /// pressed). The disc it shows is stored first, and changed after if it chose another.
    pub fn with_device<T: DriveDevice, R>(&mut self, drive: FdcDrive, act: impl FnOnce(&mut T) -> R) -> Option<R> {
        self.device::<T>(drive)?;
        self.config_changes += 1;
        self.tell_device(drive.index(), |device| device.as_any_mut().downcast_mut().map(act))?
    }

    /// The names of the devices in place of drives.
    pub fn device_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.devices.iter().flatten().map(|device| device.name())
    }

    /// What the devices in place of drives have for the user to know.
    pub fn take_notices(&mut self) -> Vec<String> {
        self.devices.iter_mut().flatten().filter_map(|device| device.take_notice()).collect()
    }

    /// The machine is switched on: the devices in place of drives too.
    pub fn power_on_devices(&mut self) {
        for unit in 0..self.devices.len() {
            self.tell_device(unit, |device| device.power_on());
        }
    }

    /// Whether the disc of `drive` is the one a device in its place gave.
    pub fn keeps_device_disc(&self, drive: FdcDrive) -> bool {
        self.devices[drive.index()].as_ref().is_some_and(|device| device.keeps_disc())
    }

    /// The disc of the device in place of `drive`, written by the FDC, kept where the device keeps
    /// it. Whether the disc is such a device's.
    pub fn store_device_disc(&mut self, drive: FdcDrive) -> bool {
        let unit = drive.index();
        let Some(device) = self.devices[unit].as_mut().filter(|device| device.keeps_disc()) else {
            return false;
        };
        if let (true, Some(disc)) = (self.drives[unit].modified, &self.drives[unit].disc) {
            // (one that cannot be is still modified: it is tried again)
            self.drives[unit].modified = device.store(disc).is_err();
        }
        true
    }

    /// `tell` told to the device of `unit`, then what it changed taken: its disc, its cylinder.
    pub(super) fn tell_device<R>(&mut self, unit: usize, tell: impl FnOnce(&mut dyn DriveDevice) -> R) -> Option<R> {
        self.devices.get(unit)?.as_ref()?;
        self.store_device_disc(if unit == 0 { FdcDrive::A } else { FdcDrive::B });
        let device = self.devices[unit].as_mut()?;
        let told = tell(&mut **device);
        if let Some(cylinder) = device.take_cylinder() {
            self.drives[unit].track = cylinder;
            device.head_moved(cylinder);
        }
        if let Some(disc) = device.take_change() {
            let drive = &mut self.drives[unit];
            drive.disc = disc;
            drive.flipped = false;
            drive.modified = false;
            drive.cursor = 0;
            drive.reads.clear();
            self.disc_swaps += 1;
            self.drive_lost(unit, true);
        }
        Some(told)
    }

    pub(super) fn tell_devices_their_cylinder(&mut self) {
        for unit in 0..self.devices.len() {
            let track = self.drives[unit].track;
            self.tell_device(unit, |device| device.head_moved(track));
        }
    }

    /// The track a device makes itself under the head `head` of `unit`.
    pub(super) fn device_track(&self, unit: usize, head: u8) -> Option<&Track> {
        self.devices.get(unit)?.as_ref()?.own_track(head)
    }

    /// The last cylinder the head of `unit` reaches.
    pub(super) fn last_cylinder(&self, unit: usize) -> u8 {
        match self.devices.get(unit) {
            Some(Some(_)) => LAST_CYLINDER,
            _ => self.drives[unit].kind.max_track(),
        }
    }

    /// Something is there for the head of `unit` to read.
    pub(super) fn has_medium(&self, unit: usize) -> bool {
        self.drives[unit].disc.is_some() || matches!(self.devices.get(unit), Some(Some(device)) if device.ready())
    }

    /// A drive is wired there. A CPC comes with one: a 3" drive B is connected once a disc is in it.
    pub(super) fn is_connected(&self, drive: usize) -> bool {
        drive == 0 || self.drives[drive].kind != DriveKind::ThreeInch || self.has_medium(drive)
    }

    pub fn drive_kind(&self, drive: FdcDrive) -> DriveKind {
        self.drives[drive.index()].kind
    }

    /// Take the disc out of a 3" drive and put it back the other side up: the head now reads the
    /// image's other side (an image with a single side has nothing on the other: unformatted).
    /// Like any disc change, the drive's ready line toggles. Returns the side now read (0 = A),
    /// None when the drive is empty or a 3.5" one (its FDC selects the side).
    pub fn flip_disc(&mut self, drive: FdcDrive) -> Option<u8> {
        let unit = drive.index();
        let d = &mut self.drives[unit];
        if d.disc.is_none() || !d.kind.can_flip() {
            return None;
        }
        d.flipped = !d.flipped;
        d.cursor = 0;
        self.config_changes += 1;
        d.reads.clear();
        self.disc_changed(unit);
        Some(u8::from(self.drives[unit].flipped))
    }

    /// The side of the disc under the head of a 3" drive (0 = A, 1 = B).
    pub fn disc_side(&self, drive: FdcDrive) -> u8 {
        u8::from(self.drives[drive.index()].flipped)
    }

    /// The side of the disc the head of `unit` reads now: on a 3" drive the side put up; on a
    /// 3.5" one the head selected by the command running on it (a multi-track read goes on to
    /// head 1), else by the last command that addressed it.
    pub fn side_read(&self, unit: usize) -> u8 {
        let unit = drive_of(unit);
        let head = if self.phase == Phase::Execution && drive_of(self.xfer.unit) == unit {
            self.xfer.head
        } else {
            self.recent
                .iter()
                .rev()
                .filter(|record| {
                    // Specify and Sense Interrupt Status name no drive
                    let code = record.command.first().map_or(0, |c| c & 0x1f);
                    !matches!(code, 0x03 | 0x08) && record.command.len() > 1
                })
                .find(|record| drive_of(usize::from(record.command[1])) == unit)
                .map_or(0, |record| (record.command[1] >> 2) & 1)
        };
        self.surface(unit, head)
    }

    /// The side of the image the FDC's head `head` reads on `unit`: on a 3" drive the side put
    /// up, whatever the FDC asks; on a 3.5" drive the head selected.
    pub(super) fn surface(&self, unit: usize, head: u8) -> u8 {
        let drive = &self.drives[unit];
        drive.kind.surface(drive.flipped, head)
    }

    /// The FDC wrote to the disc of a drive since it went in or since [`Fdc::mark_saved`].
    pub fn is_modified(&self, drive: FdcDrive) -> bool {
        self.drives[drive.index()].modified
    }

    /// The disc of a drive was saved: not modified any more.
    pub fn mark_saved(&mut self, drive: FdcDrive) {
        self.drives[drive.index()].modified = false;
    }

    pub fn has_disk(&self, drive: FdcDrive) -> bool {
        self.drives[drive.index()].disc.is_some()
    }

    /// The disc in a drive, with whatever the FDC wrote to it.
    pub fn image(&self, drive: FdcDrive) -> Option<&DiscImage> {
        self.drives[drive.index()].disc.as_ref()
    }

    /// Change the disc of a drive with `edit` (a disc editor's change): it is modified when the
    /// change is made. `None` when the drive is empty.
    pub fn edit_image<T>(
        &mut self,
        drive: FdcDrive,
        edit: impl FnOnce(&mut DiscImage) -> Result<T, String>,
    ) -> Option<Result<T, String>> {
        let slot = &mut self.drives[drive.index()];
        let result = edit(slot.disc.as_mut()?);
        if result.is_ok() {
            slot.modified = true;
            self.disc_writes += 1;
        }
        Some(result)
    }

    /// Put back the disc of `drive` as it was when the changes to the discs numbered `writes`
    /// (see [`Fdc::disc_writes`]): the past kept going back over a write. The drive, its head and
    /// its ready line are left as they are; the disc is modified (it differs from the one now).
    /// Nothing when the drive is empty.
    pub fn put_back_disc(&mut self, drive: FdcDrive, image: DiscImage, writes: u64) {
        let slot = &mut self.drives[drive.index()];
        if slot.disc.is_some() {
            slot.disc = Some(image);
            slot.modified = true;
        }
        self.disc_swaps += 1;
        self.disc_writes = writes;
    }

    /// The changes to the discs are numbered `writes` from now on: the past kept went back to a
    /// time the discs were the same.
    pub fn set_disc_writes(&mut self, writes: u64) {
        self.disc_writes = writes;
    }
}
