// SPDX-License-Identifier: Apache-2.0

//! The marks that show what an upgrade has got to.
//!
//! `docs/swap.md` has the reasons for all of this. Each mark takes a whole
//! *unit*, and has a hash that covers everything else in it. If the upgrade
//! slot is sectored, a unit is 16 bytes rounded up to the write size, and each
//! mark has two of its own. If not, a unit is a page, and there are two, which
//! the marks take turns to use. "Finished" and "replacing" are written to both of
//! them.
//!
//! | Offset | Size | Contents |
//! |---|---|---|
//! | 0 | 1 | the state, which is the value of the [`Mark`] |
//! | 1 | 7 | reserved, and zero |
//! | 8 | 8 | the hash |
//! | 16 | the rest of the unit | reserved, and zero |
//!
//! The hash is of the first 8 bytes, and then what is after the hash. A mark
//! where anything reserved is not zero is not valid. If that gets a meaning
//! later, code that does not know it then does not act on the mark.
//!
//! A mark means the same in every upgrade. Nothing ties it to one, so the marks
//! have to be erased before the next.
//!
//! A mark may always have been interrupted, so all of them are read as
//! unstable.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{Hasher, PAGE_HASH_SIZE};
use crate::layout::Layout;
use crate::trailer::{MARK_SIZE, Trailers, sectored_unit_size};

/// Where the hash is in a mark.
const HASH: usize = 8;

const _: () = assert!(HASH + PAGE_HASH_SIZE == MARK_SIZE as usize);

/// How many units each mark has, if the upgrade slot is sectored.
const SECTORED_COPIES: u32 = 2;

/// Something that is known about an upgrade, once it has been written.
///
/// The values are neither of those that erased flash has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The application wrote the whole of the new image.
    Requested = 1,
    /// The bootloader accepted the request, and wrote the whole table.
    Started = 2,
    /// The install completed, and the new image may have been started.
    Testing = 3,
    /// The application wants to keep the new image.
    Confirmed = 4,
    /// The bootloader decided to put the old image back.
    Revert = 5,
    /// There is nothing left to do.
    Finished = 6,
    /// The new image is being copied over one that could not be started.
    Replacing = 7,
    /// The same, written where it outlasts the others while they are erased.
    /// This is only used if the upgrade slot is sectored.
    Closed = 8,
}

impl Mark {
    /// The marks that are in the trailer, in the order of their units there.
    const IN_TRAILER: [Mark; 7] = [
        Mark::Requested,
        Mark::Started,
        Mark::Testing,
        Mark::Confirmed,
        Mark::Revert,
        Mark::Finished,
        Mark::Replacing,
    ];
}

/// The marks that were found to be valid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found(u16);

impl Found {
    fn add(&mut self, mark: Mark) {
        self.0 |= 1 << mark as u8;
    }

    /// Whether a mark is among them.
    pub(crate) fn has(&self, mark: Mark) -> bool {
        self.0 & 1 << mark as u8 != 0
    }

    /// Whether there are none.
    pub(crate) fn is_empty(&self) -> bool {
        self.0 == 0
    }
}

/// Where the marks are, and the space for the table.
///
/// This comes from the layout alone, so nothing in flash can change it. The
/// offsets are in the device of the upgrade slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Marks {
    device: usize,
    page_size: u32,
    /// The first page of the slot, which can hold "closed".
    first_page: u32,
    /// The start of the space for the table.
    table: u32,
    /// The start of the marks, which is the end of that space.
    start: u32,
    /// The end of the marks and of the slot.
    end: u32,
    unit_size: u32,
    /// Whether the marks share a page with each other and with the table.
    sectored: bool,
}

impl Marks {
    /// Find where the marks are. This fails with [`Error::SlotTooSmall`] if
    /// there is no room for them.
    pub(crate) fn new(layout: &Layout) -> Result<Self, Error> {
        let trailers = Trailers::new(layout)?;
        let page_size = layout.page_size();
        // "Closed" has to fit in a page, as every mark does on paged flash. A
        // buffer then always has room for a mark as well.
        if page_size < MARK_SIZE {
            return Err(Error::SlotTooSmall);
        }
        let (slot, space) = (layout.upgrade(), trailers.table());
        let sectored = !space.has_own_pages();
        let table = slot.offset() + space.offset();
        Ok(Marks {
            device: slot.device(),
            page_size,
            first_page: slot.offset(),
            table,
            start: table + space.size(),
            end: slot.offset() + slot.size(),
            unit_size: if sectored {
                sectored_unit_size(layout)
            } else {
                page_size
            },
            sectored,
        })
    }

    /// How many units a mark in the trailer has.
    ///
    /// On paged flash, "finished" has one on both pages. An earlier mark may still be
    /// unstable when the upgrade ends, and can later read as the one that it
    /// replaced. This leaves nothing of either page that could be. "Replacing" does
    /// too, so that there is always one while the other is written.
    fn copies(&self, mark: Mark) -> u32 {
        if self.sectored {
            SECTORED_COPIES
        } else if matches!(mark, Mark::Finished | Mark::Replacing) {
            2
        } else {
            1
        }
    }

    /// Where one of the units of a mark is.
    fn unit(&self, mark: Mark, copy: u32) -> u32 {
        let index = match mark {
            Mark::Closed => return self.first_page,
            _ if self.sectored => (mark as u32 - 1) * SECTORED_COPIES + copy,
            // What replaces each mark is always something that can take its
            // place, and losing both of them has to be safe.
            Mark::Started | Mark::Testing | Mark::Confirmed => 0,
            Mark::Requested | Mark::Revert => 1,
            // The first is where it replaces what asked for the swap.
            Mark::Finished => 1 - copy,
            Mark::Replacing => copy,
        };
        self.start + index * self.unit_size
    }

    /// Find every mark that is valid.
    pub(crate) fn find(
        &self,
        devices: &[&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<Found, Error> {
        let mut found = Found::default();
        for mark in Mark::IN_TRAILER {
            for copy in 0..self.copies(mark) {
                if self.is_valid(devices, mark, self.unit(mark, copy), buffer)? {
                    found.add(mark);
                }
            }
        }
        if self.sectored && self.is_valid(devices, Mark::Closed, self.first_page, buffer)? {
            found.add(Mark::Closed);
        }
        Ok(found)
    }

    /// Whether the unit at `offset` holds a mark. One that cannot be read does
    /// not.
    fn is_valid(
        &self,
        devices: &[&mut dyn Flash],
        mark: Mark,
        offset: u32,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        match self.check_unit(&*devices[self.device], mark, offset, buffer.data()) {
            Err(Error::Ecc) => Ok(false),
            result => result,
        }
    }

    fn check_unit(
        &self,
        flash: &dyn Flash,
        mark: Mark,
        offset: u32,
        buf: &mut [u8],
    ) -> Result<bool, Error> {
        let mut header = [0; MARK_SIZE as usize];
        flash.read_unstable(offset, &mut header)?;
        if header[0] != mark as u8 {
            return Ok(false);
        }
        let mut is_zero = header[1..HASH].iter().all(|&byte| byte == 0);
        let mut hasher = Hasher::new();
        hasher.update(&header[..HASH]);
        let mut done = MARK_SIZE;
        while done < self.unit_size {
            let len = buf.len().min((self.unit_size - done) as usize);
            flash.read_unstable(offset + done, &mut buf[..len])?;
            is_zero &= buf[..len].iter().all(|&byte| byte == 0);
            hasher.update(&buf[..len]);
            done += len as u32;
        }
        Ok(is_zero && hasher.finish() == header[HASH..])
    }

    /// Whether anything at all is in the place of a mark, once the marks were
    /// erased. That shows that a write of it had started, and so that what
    /// comes before the mark is complete, even if the mark itself is not valid.
    pub(crate) fn has_begun(
        &self,
        devices: &[&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        let flash = &*devices[self.device];
        for copy in 0..self.copies(mark) {
            let offset = self.unit(mark, copy);
            if !blank::is_blank(flash, offset, self.unit_size, buffer.data())? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Write a mark, and return once it is stable.
    ///
    /// On paged flash, this replaces the mark that each page had. On sectored
    /// flash it writes each unit that is not valid. If the write of one was
    /// interrupted, that repeats it. One that is valid is left alone, as the
    /// device may not allow it to be written again.
    pub(crate) fn write(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        for copy in 0..self.copies(mark) {
            let offset = self.unit(mark, copy);
            if !self.sectored {
                self.replace_page(devices, mark, offset, buffer)?;
            } else if !self.is_valid(devices, mark, offset, buffer)? {
                self.write_unit(devices, mark, offset, buffer)?;
            }
        }
        Ok(())
    }

    /// Write "replacing", before the primary slot changes. This has to be done on
    /// every boot, even if it is there.
    ///
    /// On paged flash, it goes on both pages. Either can be unstable: it may have been
    /// interrupted, or "finished" may have been. One could later show that there is
    /// nothing to do, or that nothing was requested, with the copy only partly
    /// done. One that has this mark is left until the other is written.
    ///
    /// On sectored flash, one unit is enough. The device may allow no more writes to
    /// the first, if that was interrupted twice. No old image can be started then,
    /// so to give up would leave nothing.
    pub(crate) fn write_replacing(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let mark = Mark::Replacing;
        let units = [self.unit(mark, 0), self.unit(mark, 1)];
        if !self.sectored {
            let has_first = self.is_valid(devices, mark, units[0], buffer)?;
            for copy in [usize::from(has_first), usize::from(!has_first)] {
                self.replace_page(devices, mark, units[copy], buffer)?;
            }
            return Ok(());
        }
        let mut count = 0;
        for offset in units {
            if !self.is_valid(devices, mark, offset, buffer)? {
                // What it then reads as shows whether that worked.
                let result = self.write_unit(devices, mark, offset, buffer);
                if result == Err(Error::PowerLoss) {
                    return result;
                }
            }
            count += u32::from(self.is_valid(devices, mark, offset, buffer)?);
        }
        if count == 0 {
            return Err(Error::Device);
        }
        Ok(())
    }

    /// Whether a write of "finished" had started, on sectored flash. On paged flash,
    /// this is always false, as its place can have another mark.
    pub(crate) fn has_begun_to_finish(
        &self,
        devices: &[&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        Ok(self.sectored && self.has_begun(devices, Mark::Finished, buffer)?)
    }

    /// Whether "finished" is there, but may be from before the copy that "replacing"
    /// asks for was made again. This is only possible on sectored flash.
    ///
    /// The first unit may have been interrupted, and have read as blank in a boot
    /// that then made the copy again. The second is only written once the first is
    /// valid or was repeated, after a complete copy, so both are enough. "Closed" is
    /// only written after both.
    pub(crate) fn is_finish_in_doubt(
        &self,
        devices: &[&mut dyn Flash],
        found: &Found,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        Ok(self.sectored
            && found.has(Mark::Replacing)
            && found.has(Mark::Finished)
            && !found.has(Mark::Closed)
            && !self.has_every_unit(devices, Mark::Finished, buffer)?)
    }

    /// Write any unit that a mark lacks, before it is relied on. The mark must have
    /// been found.
    ///
    /// On paged flash, only "finished" can lack one here, and which one matters. If it is
    /// the second, the first may have been interrupted, and only look valid. It is
    /// then written again before the second is, as what that replaces still shows
    /// that the upgrade had got this far. If it is only the first, cleaning up has
    /// started, and both are left alone.
    pub(crate) fn complete(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let last = self.unit(mark, self.copies(mark) - 1);
        if self.sectored || !self.is_valid(devices, mark, last, buffer)? {
            return self.write(devices, mark, buffer);
        }
        Ok(())
    }

    /// Write "closed" if the marks share a sector with each other, before they
    /// are erased. The upgrade must be over, if it was ever requested.
    ///
    /// This does nothing unless every unit of "finished" is valid. If one is
    /// not, then either the upgrade was never requested, or the erase of the
    /// marks had started. That shows that "closed" is complete, and to write
    /// it again would put it at risk. If "closed" is valid, "requested" has to be
    /// as well, for the same reason. It may never have been completely valid, but
    /// if "closed" is not valid either, the erase cannot have started.
    pub(crate) fn close(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        if !self.sectored {
            return Ok(());
        }
        if !self.has_every_unit(devices, Mark::Finished, buffer)? {
            return Ok(());
        }
        if self.is_valid(devices, Mark::Closed, self.first_page, buffer)?
            && !self.has_every_unit(devices, Mark::Requested, buffer)?
        {
            return Ok(());
        }
        self.replace_page(devices, Mark::Closed, self.first_page, buffer)
    }

    fn has_every_unit(
        &self,
        devices: &[&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        for copy in 0..self.copies(mark) {
            if !self.is_valid(devices, mark, self.unit(mark, copy), buffer)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Erase the page at `offset`, and write a mark there. On memory that needs no
    /// erase, the write replaces what was there.
    fn replace_page(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        offset: u32,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        devices[self.device].erase(offset, self.page_size)?;
        self.write_unit(devices, mark, offset, buffer)
    }

    fn write_unit(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        offset: u32,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let flash = &mut *devices[self.device];
        let buf = buffer.data();
        buf.fill(0);

        let mut header = [0; MARK_SIZE as usize];
        header[0] = mark as u8;
        let mut hasher = Hasher::new();
        hasher.update(&header[..HASH]);
        let mut left = (self.unit_size - MARK_SIZE) as usize;
        while left > 0 {
            let len = buf.len().min(left);
            hasher.update(&buf[..len]);
            left -= len;
        }
        header[HASH..].copy_from_slice(&hasher.finish());

        // Only memory that needs no erase can take more than one piece here.
        // The first has everything that is not zero, so the mark is either
        // there or not, wherever this is interrupted.
        buf[..header.len()].copy_from_slice(&header);
        let mut done = 0;
        while done < self.unit_size {
            let len = buf.len().min((self.unit_size - done) as usize);
            flash.write(offset + done, &buf[..len])?;
            buf[..header.len()].fill(0);
            done += len as u32;
        }
        Ok(())
    }

    /// Erase the table and the marks. `is_over` is whether the marks show that an
    /// upgrade has finished. If not, one must never have been requested, or the
    /// request must not have completed. "Closed" has to be there by now, if it is
    /// needed.
    ///
    /// Marks that are left must not be misunderstood while others are erased, so
    /// the order matters. `docs/swap.md` has the reasons.
    pub(crate) fn erase_all(
        &self,
        devices: &mut [&mut dyn Flash],
        is_over: bool,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let page_size = self.page_size;
        if self.sectored {
            let flash = &mut *devices[self.device];
            // The table and the marks may each start within a page. Slots start
            // on a page. "Closed" stays, until the next image is written over
            // it.
            let table = self.table - self.table % page_size;
            let marks = self.start - self.start % page_size;
            blank::wipe(flash, marks, self.end - marks, buffer.data())?;
            if table < marks {
                blank::wipe(flash, table, marks - table, buffer.data())?;
            }
            return Ok(());
        }

        let table = (self.table, self.start - self.table);
        let page = |mark| (self.unit(mark, 0), page_size);
        // "Requested" may have been interrupted, and could still count later, so the
        // page with that goes first. After an upgrade, both pages have "finished",
        // and the other one stays until nothing else is left. That may have been
        // interrupted too, and could read as the mark that it replaced.
        let order = if is_over {
            self.replace_page(devices, Mark::Finished, page(Mark::Started).0, buffer)?;
            [page(Mark::Requested), table, page(Mark::Started)]
        } else {
            [page(Mark::Requested), page(Mark::Started), table]
        };
        for (offset, size) in order {
            blank::wipe(&mut *devices[self.device], offset, size, buffer.data())?;
        }
        Ok(())
    }

    /// Check that [`erase_all`](Self::erase_all) seems to have completed, and
    /// fail with [`Error::NotErased`] if not.
    pub(crate) fn check_erased(
        &self,
        devices: &[&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let flash = &*devices[self.device];
        blank::check(flash, self.table, self.end - self.table, buffer.data())
    }
}

/// These cover what needs to know the format. The rest is tested in `sim`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Slot;
    use crate::test_flash::{SIZE, TestFlash};

    const ALL: [Mark; 8] = [
        Mark::Requested,
        Mark::Started,
        Mark::Testing,
        Mark::Confirmed,
        Mark::Revert,
        Mark::Finished,
        Mark::Replacing,
        Mark::Closed,
    ];

    /// An upgrade slot that fills one device. The primary slot has another.
    struct Setup {
        primary: TestFlash,
        upgrade: TestFlash,
        marks: Marks,
    }

    impl Setup {
        fn new(upgrade: TestFlash) -> Self {
            let mut setup = Setup {
                primary: TestFlash::new(upgrade.page_size, 8),
                marks: marks(&upgrade).unwrap(),
                upgrade,
            };
            setup.upgrade.data.fill(0xff);
            setup
        }

        fn run<R>(
            &mut self,
            call: impl FnOnce(&Marks, &mut [&mut dyn Flash], &mut Buffer<'_>) -> R,
        ) -> R {
            let marks = self.marks;
            self.with_layout(|devices, _, buffer| call(&marks, devices, buffer))
        }

        fn with_layout<R>(
            &mut self,
            call: impl FnOnce(&mut [&mut dyn Flash], &Layout, &mut Buffer<'_>) -> R,
        ) -> R {
            let devices: &mut [&mut dyn Flash] = &mut [&mut self.primary, &mut self.upgrade];
            let layout = layout(devices).unwrap();
            // Only a page of this is used, but a signature may need more.
            let mut data = [0; SIZE];
            let mut buffer = Buffer::new(&layout, &mut data).unwrap();
            call(devices, &layout, &mut buffer)
        }

        fn write(&mut self, mark: Mark) {
            self.run(|marks, devices, buffer| marks.write(devices, mark, buffer))
                .unwrap();
        }

        fn find(&mut self) -> Found {
            self.run(|marks, devices, buffer| marks.find(devices, buffer))
                .unwrap()
        }
    }

    fn layout(devices: &[&mut dyn Flash]) -> Result<Layout, Error> {
        let slot = |device: usize| Slot::new(device, 0, devices[device].size());
        Layout::new(devices, slot(0), slot(1))
    }

    fn marks(upgrade: &TestFlash) -> Result<Marks, Error> {
        let mut primary = TestFlash::new(upgrade.page_size, 1);
        let mut upgrade = upgrade.clone();
        let layout = layout(&[&mut primary, &mut upgrade])?;
        Marks::new(&layout)
    }

    /// Each kind of device, with where each mark is and the size of its units.
    fn setups() -> [(TestFlash, [&'static [usize]; 8], usize); 4] {
        // Pages A and B are the last two.
        let (a, b): (&[usize], &[usize]) = (&[SIZE - 128], &[SIZE - 64]);
        let finished: &[usize] = &[SIZE - 64, SIZE - 128];
        let replacing: &[usize] = &[SIZE - 128, SIZE - 64];
        let paged = [b, a, a, a, b, finished, replacing, &[]];
        [
            (
                TestFlash::new(128, 8),
                [
                    &[SIZE - 224, SIZE - 208],
                    &[SIZE - 192, SIZE - 176],
                    &[SIZE - 160, SIZE - 144],
                    &[SIZE - 128, SIZE - 112],
                    &[SIZE - 96, SIZE - 80],
                    &[SIZE - 64, SIZE - 48],
                    &[SIZE - 32, SIZE - 16],
                    &[0],
                ],
                16,
            ),
            (
                TestFlash::new(128, 32),
                [
                    &[SIZE - 448, SIZE - 416],
                    &[SIZE - 384, SIZE - 352],
                    &[SIZE - 320, SIZE - 288],
                    &[SIZE - 256, SIZE - 224],
                    &[SIZE - 192, SIZE - 160],
                    &[SIZE - 128, SIZE - 96],
                    &[SIZE - 64, SIZE - 32],
                    &[0],
                ],
                32,
            ),
            (TestFlash::new(64, 64), paged, 64),
            (TestFlash::new(64, 4).without_erase(), paged, 64),
        ]
    }

    #[test]
    fn has_the_documented_format() {
        for (flash, places, unit_size) in setups() {
            for (state, (mark, places)) in (1..).zip(ALL.into_iter().zip(places)) {
                let mut setup = Setup::new(flash.clone());
                if places.is_empty() {
                    continue;
                }
                if mark == Mark::Closed {
                    setup.write(Mark::Finished);
                    setup
                        .run(|marks, devices, buffer| marks.close(devices, buffer))
                        .unwrap();
                } else {
                    setup.write(mark);
                }

                let mut expected = [0; 64];
                let expected = &mut expected[..unit_size];
                expected[0] = state;
                let mut hasher = Hasher::new();
                hasher.update(&expected[..8]);
                hasher.update(&expected[16..]);
                expected[8..16].copy_from_slice(&hasher.finish());
                for &place in places {
                    let found = &setup.upgrade.data[place..place + unit_size];
                    assert_eq!(found, expected, "{mark:?}");
                }
                assert!(setup.find().has(mark));
            }
        }
    }

    /// Any change to a unit makes it invalid, and so does being in the place of
    /// another mark.
    #[test]
    fn rejects_what_is_not_a_mark() {
        for (flash, places, unit_size) in setups() {
            let blank = Setup::new(flash.clone()).upgrade.data;
            for (mark, places) in ALL.into_iter().zip(places).take(7) {
                let mut setup = Setup::new(flash.clone());
                setup.write(mark);
                let mut unit = [0; 64];
                let unit = &mut unit[..unit_size];
                unit.copy_from_slice(&setup.upgrade.data[places[0]..][..unit_size]);

                setup.upgrade.data = blank;
                for at in 0..unit_size {
                    for bit in 0..8 {
                        unit[at] ^= 1 << bit;
                        setup.upgrade.data[places[0]..][..unit_size].copy_from_slice(unit);
                        assert!(setup.find().is_empty(), "{mark:?}, {at}");
                        unit[at] ^= 1 << bit;
                    }
                }
                for place in (0..SIZE).step_by(unit_size) {
                    setup.upgrade.data = blank;
                    setup.upgrade.data[place..][..unit_size].copy_from_slice(unit);
                    let found = !setup.find().is_empty();
                    assert_eq!(found, places.contains(&place), "{mark:?} at {place}");
                }
            }
        }
    }

    /// Whatever is reserved has to be zero, even if the hash matches.
    #[test]
    fn rejects_what_uses_reserved_space() {
        for (flash, places, unit_size) in setups() {
            let blank = Setup::new(flash.clone()).upgrade.data;
            for (mark, places) in ALL.into_iter().zip(places) {
                let Some(&place) = places.first() else {
                    continue;
                };
                for at in (1..8).chain(16..unit_size) {
                    for value in [0, 1, 0x80, 0xff] {
                        let mut setup = Setup::new(flash.clone());
                        setup.upgrade.data = blank;
                        let unit = &mut setup.upgrade.data[place..][..unit_size];
                        unit.fill(0);
                        unit[0] = mark as u8;
                        unit[at] = value;
                        let mut hasher = Hasher::new();
                        hasher.update(&unit[..8]);
                        hasher.update(&unit[16..]);
                        unit[8..16].copy_from_slice(&hasher.finish());
                        assert_eq!(setup.find().has(mark), value == 0, "{mark:?}, {at}");
                    }
                }
            }
        }
    }

    /// Only a unit that is not valid is written, so that a unit is never
    /// written more often than it has to be.
    #[test]
    fn completes_only_what_is_missing() {
        let mut setup = Setup::new(TestFlash::new(128, 8));
        setup.write(Mark::Finished);
        assert_eq!(setup.upgrade.changes, 2);
        setup.write(Mark::Finished);
        assert_eq!(setup.upgrade.changes, 2);
        for at in [SIZE - 64, SIZE - 48] {
            let before = setup.upgrade.data;
            let changes = setup.upgrade.changes;
            setup.upgrade.data[at] ^= 1;
            setup
                .run(|marks, devices, buffer| marks.complete(devices, Mark::Finished, buffer))
                .unwrap();
            assert_eq!(setup.upgrade.changes, changes + 1);
            assert_eq!(setup.upgrade.data, before);
        }

        // On paged flash, the same goes for the pages.
        let mut setup = Setup::new(TestFlash::new(64, 64));
        setup.write(Mark::Finished);
        let before = setup.upgrade.data;
        for (at, changes) in [(0, 0), (SIZE - 128, 4), (SIZE - 64, 0)] {
            setup.upgrade.data = before;
            setup.upgrade.data[at] ^= 1;
            let damaged = setup.upgrade.data;
            let start = setup.upgrade.changes;
            setup
                .run(|marks, devices, buffer| marks.complete(devices, Mark::Finished, buffer))
                .unwrap();
            assert_eq!(setup.upgrade.changes, start + changes, "{at}");
            let expected = if changes == 0 { damaged } else { before };
            assert_eq!(setup.upgrade.data, expected, "{at}");
        }
    }

    /// Every combination of marks can be forged, with or without a valid table:
    /// each unit may be blank, valid, or have something else in it. There is
    /// always a good image to start. The flash panics if it is accessed outside the
    /// slots, which fill the devices.
    #[cfg(feature = "front-end-test")]
    #[test]
    fn forged_marks_do_no_more_than_real_ones() {
        use crate::application;
        use crate::boot::boot;
        use crate::digest::{Digest, DigestHasher};
        use crate::front_end::TrustAnchor;
        use crate::table::{self, Sizes};

        let mut results = [0; 3];
        for (flash, places, unit_size) in setups() {
            let mut setup = Setup::new(flash);
            for (index, byte) in setup.primary.data.iter_mut().enumerate() {
                *byte = (index / 5) as u8;
            }
            let page_size = setup.upgrade.page_size as usize;
            for (index, byte) in setup.upgrade.data[..2 * page_size].iter_mut().enumerate() {
                *byte = (index / 3) as u8;
            }
            setup.upgrade.data[2 * page_size..3 * page_size]
                .copy_from_slice(&setup.primary.data[page_size..2 * page_size]);
            // Each image has two pages, and says that it starts somewhere else.
            let anchors = [(&setup.primary, 1), (&setup.upgrade, 2)].map(|(flash, start)| {
                let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
                hasher.update(&flash.data[..2 * page_size]);
                TrustAnchor::new(hasher.finish(), 2 * page_size as u32, start)
            });
            let blank = setup.upgrade.data;
            setup.with_layout(|devices, layout, buffer| {
                let sizes = Sizes::new(2 * page_size as u32, 2 * page_size as u32);
                table::write(devices, layout, &sizes, buffer).unwrap();
            });
            let start = (setup.primary.clone(), [blank, setup.upgrade.data]);

            // What to put in one place: each valid mark, and then garbage.
            let sectored = !places[7].is_empty();
            let mut units = [[0x5a; 64]; 9];
            for (unit, mark) in units.iter_mut().zip(ALL) {
                let place = if mark == Mark::Closed {
                    0
                } else {
                    places[mark as usize - 1][0]
                };
                if mark != Mark::Closed || sectored {
                    setup.upgrade.data = blank;
                    setup
                        .run(|marks, devices, buffer| {
                            marks.write_unit(devices, mark, place as u32, buffer)
                        })
                        .unwrap();
                    unit[..unit_size].copy_from_slice(&setup.upgrade.data[place..][..unit_size]);
                }
            }

            // Each digit of the number says what one mark, or one page, has.
            let count: usize = if sectored {
                4 * 5usize.pow(6) * 2
            } else {
                10 * 10
            };
            for (number, table) in (0..count).flat_map(|number| [(number, 0), (number, 1)]) {
                setup.primary = start.0.clone();
                setup.upgrade.data = start.1[table];
                let mut put = |place: usize, unit: usize| {
                    setup.upgrade.data[place..][..unit_size]
                        .copy_from_slice(&units[unit][..unit_size]);
                };
                if sectored {
                    let mut rest = number;
                    for (mark, places) in places.iter().take(7).enumerate() {
                        match rest % 5 {
                            0 => (),
                            1 => put(places[0], mark),
                            2 => put(places[1], mark),
                            3 => {
                                put(places[0], mark);
                                put(places[1], mark);
                            }
                            _ => put(places[0], 8),
                        }
                        rest /= 5;
                    }
                    if rest == 1 {
                        put(0, 7);
                    }
                } else {
                    for (place, digit) in [(SIZE - 128, number % 10), (SIZE - 64, number / 10)] {
                        if digit < 9 {
                            put(place, digit);
                        }
                    }
                }

                let forged = (setup.primary.clone(), setup.upgrade.data);
                for operation in 0..4 {
                    (setup.primary, setup.upgrade.data) = forged.clone();
                    let result = setup.with_layout(|devices, layout, buffer| match operation {
                        0 => boot(devices, layout, &anchors, buffer).map(|start| {
                            assert_eq!(start.device(), 0);
                            assert!([1, 2].contains(&start.offset()));
                        }),
                        1 => application::confirm(devices, layout, buffer),
                        2 => application::clean_up(devices, layout, buffer),
                        _ => application::request(devices, layout, buffer),
                    });
                    // Nothing in the marks can make a boot or a confirmation
                    // fail.
                    let allowed = match operation {
                        0 | 1 => None,
                        2 => Some(Error::UpgradeInProgress),
                        _ => Some(Error::NotErased),
                    };
                    match result {
                        Ok(()) => results[0] += 1,
                        Err(Error::UpgradeInProgress) if operation == 3 => results[1] += 1,
                        Err(error) => {
                            assert_eq!(Some(error), allowed, "{number}, {table}, {operation}");
                            results[2] += 1;
                        }
                    }
                }
            }
        }
        assert!(results.iter().all(|&count| count > 0), "{results:?}");
    }

    /// "Closed" would not fit in a page. Paged flash like this is rejected
    /// along with the trailer.
    #[test]
    fn a_page_can_be_too_small() {
        assert!(marks(&TestFlash::new(16, 4)).is_ok());
        assert_eq!(
            marks(&TestFlash::new(8, 4)).map(|_| ()),
            Err(Error::SlotTooSmall)
        );
    }
}
