// SPDX-License-Identifier: Apache-2.0

//! What the front end in C does with an image, whichever format it is for.

use super::*;
#[cfg(feature = "front-end-test")]
use crate::trust::TrustAnchor;

/// `struct sb_front_end`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RawFrontEnd {
    /// A union with what each format keeps. Only C looks into it.
    pub(super) metadata: [u64; 7],
    pub(super) content: Content,
    pub(super) size: u32,
}

unsafe extern "C" {
    fn sim_open(
        devices: *mut c::sb_flash,
        layout: *const c::sb_layout,
        buffer: *mut c::sb_buffer,
        anchors: *const c::sb_trust_anchor,
        count: usize,
        front_end: *mut RawFrontEnd,
    ) -> c::sb_error;
    fn sim_commands(
        devices: *const c::sb_flash,
        layout: *const c::sb_layout,
        buffer: *const c::sb_buffer,
        front_end: *const RawFrontEnd,
        sequence: u32,
        commands: *mut RawCommand,
        room: usize,
        count: *mut usize,
    ) -> c::sb_error;
    fn sim_counter(
        devices: *const c::sb_flash,
        layout: *const c::sb_layout,
        front_end: *const RawFrontEnd,
        is_requested: bool,
        matches: bool,
        counter: *mut u64,
    ) -> c::sb_error;
}

/// A trust anchor that C made.
#[cfg(feature = "front-end-test")]
pub struct AnchorInC {
    anchor: c::sb_trust_anchor,
}

#[cfg(feature = "front-end-test")]
impl AnchorInC {
    /// Have C make one.
    pub fn new(from: &TrustAnchor) -> Self {
        AnchorInC {
            anchor: from.to_c(),
        }
    }
}

/// An image that the front end in C accepted.
#[derive(Clone, Debug)]
pub struct Opened {
    /// Where the parts of it are.
    pub content: Content,
    /// How much of the slot it takes.
    pub size: u32,
    front_end: RawFrontEnd,
}

/// Have the front end in C open the image in the primary slot. This does not
/// compare it with its digest.
pub fn open(
    devices: &mut [&mut dyn Flash],
    slots: &Slots,
    anchors: &[&AnchorInC],
    buffer: &mut [u8],
) -> Result<Opened, Error> {
    let anchors: Vec<_> = anchors.iter().map(|anchor| anchor.anchor).collect();
    let mut front_end = RawFrontEnd::default();
    // SAFETY: the devices are those of the layout, which is initialized, as are
    // the buffer and the anchors.
    let value = CCode::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
        sim_open(
            array,
            layout,
            buffer,
            anchors.as_ptr(),
            anchors.len(),
            &mut front_end,
        )
    })?;
    result_from_c(value)?;
    Ok(Opened {
        content: front_end.content,
        size: front_end.size,
        front_end,
    })
}

impl Opened {
    /// The commands that C gives for a sequence of this image, which has to be in the
    /// primary slot. If it finds a mistake, these are the ones before that.
    pub fn sequence(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
        sequence: Sequence,
    ) -> (Vec<Command>, Result<(), Error>) {
        // This is more than there is room for in the images of the tests.
        let mut commands = vec![RawCommand::default(); 1024];
        let mut count = 0;
        // SAFETY: the devices are those of the layout, which is initialized, as are
        // the buffer and the front end. There is room for as many commands as this
        // says.
        let value = CCode::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            sim_commands(
                array,
                layout,
                buffer,
                &self.front_end,
                sequence.to_c(),
                commands.as_mut_ptr(),
                commands.len(),
                &mut count,
            )
        });
        let commands = commands[..count].iter().map(Command::from_c).collect();
        (commands, value.and_then(result_from_c))
    }

    /// The security counter that C gives for this image. It is in the primary slot, or if
    /// `is_requested`, in the upgrade slot. `matches` says whether it was compared with
    /// its digest.
    pub fn counter(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        is_requested: bool,
        matches: bool,
    ) -> Result<u64, Error> {
        const UNTOUCHED: u64 = 0x5a5a_5a5a_5a5a_5a5a;
        let mut counter = UNTOUCHED;
        // SAFETY: the devices are those of the layout, which is initialized, as is
        // the front end. The counter has the right type.
        let value = CCode::with_layout(devices, slots, |array, layout| unsafe {
            sim_counter(
                array,
                layout,
                &self.front_end,
                is_requested,
                matches,
                &mut counter,
            )
        })?;
        let result = result_from_c(value);
        assert!(result.is_ok() || counter == UNTOUCHED, "it failed, and set");
        result.map(|()| counter)
    }
}
