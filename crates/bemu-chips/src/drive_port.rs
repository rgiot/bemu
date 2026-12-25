//! A drive that is more than a mechanism: one with a processor of its own in place of a disc
//! drive (a Gotek), which chooses the disc it shows and answers on a track no disc has.

use bemu_media::disc_image::{DiscImage, Track};
use std::any::Any;

/// The last cylinder such a drive's head reaches.
pub const LAST_CYLINDER: u8 = 255;

/// What is in place of a disc drive. The FDC keeps the disc it shows ([`Self::take_change`]), as
/// it does any drive's.
pub trait DriveDevice: Any {
    /// Its name, to say that its state is not saved.
    fn name(&self) -> &'static str;

    /// Whether the drive answers (a disc in it, or its key).
    fn ready(&self) -> bool;

    /// What the drive shows now, once each time it changes: `Some(None)` is no disc.
    fn take_change(&mut self) -> Option<Option<DiscImage>>;

    /// The disc in the drive is the one it gave, not one the host put in since.
    fn keeps_disc(&self) -> bool;

    /// Keep the disc it gave, which the FDC has written.
    fn store(&mut self, disc: &DiscImage) -> Result<(), String>;

    /// The host put another disc in: what is written on it is not the device's.
    fn disc_replaced(&mut self);

    /// The machine is switched on. (A disc the host put in stays.)
    fn power_on(&mut self);

    /// The head is over cylinder `cylinder`. The disc was stored if it had to be.
    fn head_moved(&mut self, cylinder: u8);

    /// The track the device makes itself, under head `head` where it is now, in place of the
    /// disc's.
    fn own_track(&self, head: u8) -> Option<&Track>;

    /// The FDC is about to read sector `index` of its own track.
    fn reading(&mut self, index: usize);

    /// The FDC has written `data` in sector `index` of its own track.
    fn written(&mut self, index: usize, data: &[u8]);

    /// The cylinder the device says its head is over, once it has been told one.
    fn take_cylinder(&mut self) -> Option<u8>;

    /// Something for the user to know (what could not be written), said once.
    fn take_notice(&mut self) -> Option<String> {
        None
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}
