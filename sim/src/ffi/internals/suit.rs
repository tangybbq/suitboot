// SPDX-License-Identifier: Apache-2.0

//! The decoder for SUIT. No image format uses it yet, so every build has it.

use suitboot::flash::{Error, Flash};

use super::{Command, RawCommand, Sequence};
use crate::config::Slots;
use crate::ffi::{CCode, c, result_from_c};

/// A part of an image. This has the same layout in C.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SuitRange {
    /// Where it starts in the image.
    pub offset: u32,
    /// The size in bytes.
    pub len: u32,
}

/// Where the parts of an envelope are. This has the same layout in C.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SuitEnvelope {
    /// The `SUIT_Digest`.
    pub digest: SuitRange,
    /// The bytes of the digest in it.
    pub digest_bytes: SuitRange,
    /// The protected header.
    pub protected_header: SuitRange,
    /// What says which key it is signed with.
    pub key_id: SuitRange,
    /// The signature.
    pub signature: SuitRange,
    /// The manifest with the head of its byte string.
    pub hashed: SuitRange,
    /// The manifest itself.
    pub manifest: SuitRange,
}

/// `struct sim_suit`.
#[repr(C)]
#[derive(Default)]
pub(super) struct RawSuit {
    pub(super) has_envelope: bool,
    pub(super) envelope: SuitEnvelope,
    pub(super) has_manifest: bool,
    pub(super) sequence_number: u64,
    pub(super) components: u32,
    pub(super) counts: [usize; 3],
}

unsafe extern "C" {
    fn sim_suit_read(
        devices: *const c::sb_flash,
        layout: *const c::sb_layout,
        offset: u32,
        len: u32,
        moves_after: usize,
        commands: *mut RawCommand,
        room: usize,
        result: *mut RawSuit,
    ) -> c::sb_error;
}

/// What C read of an envelope before the first error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suit {
    /// Where its parts are.
    pub envelope: Option<SuitEnvelope>,
    /// The sequence number of the manifest, and how many components it has.
    pub manifest: Option<(u64, u32)>,
    /// The commands of each sequence.
    commands: [Vec<Command>; 3],
    /// The error, if there was one.
    pub result: Result<(), Error>,
}

impl Suit {
    /// The commands of a sequence.
    pub fn sequence(&self, sequence: Sequence) -> Vec<Command> {
        self.commands[sequence.to_c() as usize].clone()
    }
}

/// Have C read the envelope at this place in an image, and then the commands of
/// every sequence. The image is in both slots. The first `moves_after` commands
/// of each sequence are read from the upgrade slot, and the others from the
/// primary slot.
///
/// # Panics
///
/// If the slots are not valid.
pub fn read_suit(
    devices: &mut [&mut dyn Flash],
    slots: &Slots,
    range: SuitRange,
    moves_after: usize,
) -> Suit {
    // A command takes at least two bytes, and one that is not in the manifest
    // can come before them. The length may be more than there is.
    let room = range.len.min(devices[0].size()) as usize / 2 + 1;
    let mut commands = vec![RawCommand::default(); 3 * room];
    let mut raw = RawSuit::default();
    // SAFETY: the devices are those of the layout, which is initialized. There
    // is room for as many commands as this says, and the result has the right
    // type.
    let value = CCode::with_layout(devices, slots, |array, layout| unsafe {
        sim_suit_read(
            array,
            layout,
            range.offset,
            range.len,
            moves_after,
            commands.as_mut_ptr(),
            room,
            &mut raw,
        )
    });
    let result = result_from_c(value.expect("the layout should be valid"));
    let sequence = |index: usize| {
        let commands = &commands[index * room..][..raw.counts[index]];
        commands.iter().map(Command::from_c).collect()
    };
    Suit {
        envelope: raw.has_envelope.then_some(raw.envelope),
        manifest: (raw.has_manifest).then_some((raw.sequence_number, raw.components)),
        commands: [0, 1, 2].map(sequence),
        result,
    }
}
