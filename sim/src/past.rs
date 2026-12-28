// SPDX-License-Identifier: Apache-2.0

//! What is past the end of an image.

use std::ops::Range;

use suitboot::layout::Slot;

use crate::image::Image;
use crate::machine::Machine;

/// What flash has past the end of an image, which nothing may depend on.
///
/// In a unit where the image ends, the rest is always readable. It is garbage, or what
/// it would be for [`Expected`](Self::Expected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Past {
    /// Bad ECC. On a device without it, this is the same as `Garbage`.
    Bad,
    /// It is erased, which some devices cannot read. If the device needs no erase, this
    /// is the same as `Garbage`.
    Erased,
    /// Data that means nothing. It is stable.
    Garbage,
    /// It already reads as what is to be written there, but is unstable. If nothing is to
    /// be, this is the same as `Garbage`.
    Expected,
}

impl Past {
    /// Every kind.
    pub const ALL: [Past; 4] = [Past::Bad, Past::Erased, Past::Garbage, Past::Expected];

    /// Put this in a range of a slot, from the end of an image. `expected` is what is to
    /// be written after that, as far as it is known.
    pub fn put(self, machine: &mut Machine, slot: Slot, range: Range<u32>, expected: &[u8]) {
        let device = machine.config().devices()[slot.device()].clone();
        if range.start >= range.end {
            return;
        }
        // This is never what is to be there.
        let garbage = |at: u32| {
            let expected = expected.get((at - range.start) as usize);
            expected.map_or(0x5a ^ at as u8, |byte| byte ^ 0x5a)
        };
        let data: Vec<_> = (range.clone())
            .map(|at| match expected.get((at - range.start) as usize) {
                Some(&byte) if self == Past::Expected => byte,
                _ => garbage(at),
            })
            .collect();

        // The image needs the rest of the unit that it ends in to be readable.
        let write_size = device.write_size();
        let start = range.start.next_multiple_of(write_size).min(range.end);
        let (tail, rest) = data.split_at((start - range.start) as usize);
        if !tail.is_empty() {
            let unit = range.start - range.start % write_size;
            let mut data = machine
                .inspect(slot, unit, range.start - unit)
                .expect("the image should be readable");
            data.extend(tail);
            machine.load_bytes(slot, unit, &data);
        }
        if rest.is_empty() {
            return;
        }
        match self {
            Past::Bad if device.has_ecc() => machine.damage_range(slot, start..range.end),
            Past::Erased if device.erased_value().is_some() => {
                machine.load_erased(slot, start..range.end);
            }
            Past::Expected => {
                let end = range.start + expected.len() as u32;
                let end = end.next_multiple_of(write_size).clamp(start, range.end);
                let (unstable, rest) = rest.split_at((end - start) as usize);
                if !unstable.is_empty() {
                    machine.load_unstable(slot, start, unstable);
                }
                if !rest.is_empty() {
                    machine.load_bytes(slot, end, rest);
                }
            }
            _ => machine.load_bytes(slot, start, rest),
        }
    }

    /// Put this after both images, before the new one is installed.
    pub fn put_after_both(self, machine: &mut Machine, trailer: u32, old: &Image, new: &Image) {
        self.put_after_old(machine, old, new);
        self.put_after_download(machine, trailer, old, new);
    }

    /// Put this after the old image in the primary slot. An install writes the end of a
    /// longer new one there.
    pub fn put_after_old(self, machine: &mut Machine, old: &Image, new: &Image) {
        let slot = machine.config().slots().primary();
        let expected = new.data().get(old.data().len()..).unwrap_or_default();
        self.put(machine, slot, old.size()..slot.size(), expected);
    }

    /// Put this after the new image in the upgrade slot, with a trailer that starts at
    /// `trailer`. The page of the trailer has to stay blank, so it is left alone. An
    /// install writes the end of the old image there.
    pub fn put_after_download(self, machine: &mut Machine, trailer: u32, old: &Image, new: &Image) {
        let slot = machine.config().slots().upgrade();
        let page_size = machine.config().page_size();
        let end = trailer - trailer % page_size;
        // Nothing is copied to the first page.
        self.put(machine, slot, new.size()..page_size.min(end), &[]);
        let start = new.size().max(page_size);
        if start < end {
            // The old image goes one page further there.
            let expected = old.data().get((start - page_size) as usize..);
            self.put(machine, slot, start..end, expected.unwrap_or_default());
        }
    }

    /// Put this after the new image in the primary slot, as that image could in its test
    /// boot. What a revert has to put there is the rest of the old one.
    pub fn put_after_new(self, machine: &mut Machine, old: &Image, new: &Image) {
        let slot = machine.config().slots().primary();
        let expected = old.data().get(new.data().len()..).unwrap_or_default();
        self.put(machine, slot, new.size()..slot.size(), expected);
    }
}
