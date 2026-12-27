// SPDX-License-Identifier: Apache-2.0

//! The items of CBOR, read from an image.
//!
//! Only the deterministic encoding of RFC 8949, section 4.2.1, is accepted, and
//! only the types that SUIT uses here. The order of the keys in a map is left to
//! what reads the map.
//!
//! Nothing here loops over a count, or goes into an item that contains others.
//! The caller does that, and knows how deep it goes.

use crate::error::Error;
use crate::flash::Flash;
use crate::image::ImageView;

/// The most that the head of an item takes.
const LONGEST_HEAD: u32 = 9;

/// The numbers of two of the simple values.
const TRUE: u64 = 21;
const NULL: u64 = 22;

/// Fail with [`Error::NotAuthenticated`] unless this holds. That is the error
/// for anything that is wrong with the data.
pub(super) fn require(holds: bool) -> Result<(), Error> {
    if holds {
        Ok(())
    } else {
        Err(Error::NotAuthenticated)
    }
}

/// A part of an image. Its end is a `u32` as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    offset: u32,
    len: u32,
}

impl Range {
    /// This fails with [`Error::ImageBounds`] if the end is not a `u32`. It does
    /// not check that the range is within the image, as reading it does.
    pub(crate) fn new(offset: u32, len: u32) -> Result<Self, Error> {
        offset.checked_add(len).ok_or(Error::ImageBounds)?;
        Ok(Range { offset, len })
    }

    /// Where it starts, from the beginning of the image.
    pub(crate) fn offset(&self) -> u32 {
        self.offset
    }

    /// The size in bytes.
    pub(crate) fn len(&self) -> u32 {
        self.len
    }
}

/// What an item starts with: its type and a number. Text is missing, as it is
/// never accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Head {
    /// An integer that is not negative.
    Uint(u64),
    /// The integer that is this much less than -1.
    Negative(u64),
    /// The size of a byte string. The bytes are next.
    Bytes(u64),
    /// How many items an array has. They are next.
    Array(u64),
    /// How many pairs a map has. They are next.
    Map(u64),
    /// A tag, for the item that is next.
    Tag(u64),
    /// One of the simple values. A float is read as this too, with a number that
    /// none of those below has.
    Simple(u64),
}

impl Head {
    pub(super) const TRUE: Self = Head::Simple(TRUE);
    pub(super) const NULL: Self = Head::Simple(NULL);
}

/// The items in a range of an image that have not been read yet.
pub(super) struct Cbor<'a, 'd> {
    devices: &'a [&'d mut dyn Flash],
    image: &'a ImageView<'a>,
    /// Where the next one is, which is never after the end.
    at: u32,
    end: u32,
}

impl<'a, 'd> Cbor<'a, 'd> {
    pub(super) fn new(
        devices: &'a [&'d mut dyn Flash],
        image: &'a ImageView<'a>,
        range: Range,
    ) -> Self {
        Cbor {
            devices,
            image,
            at: range.offset,
            // `Range` makes sure that this cannot overflow.
            end: range.offset + range.len,
        }
    }

    /// The items in a byte string of the same image.
    pub(super) fn within(&self, range: Range) -> Self {
        Self::new(self.devices, self.image, range)
    }

    /// What has not been read yet.
    pub(super) fn rest(&self) -> Range {
        Range {
            offset: self.at,
            len: self.end - self.at,
        }
    }

    /// Check that nothing is left.
    pub(super) fn end(&self) -> Result<(), Error> {
        require(self.at == self.end)
    }

    /// Read the head of the next item. This is the only place that decides what
    /// type an item has, so an error from reading is never taken for one.
    pub(super) fn head(&mut self) -> Result<Head, Error> {
        require(self.at != self.end)?;
        let mut data = [0; LONGEST_HEAD as usize];
        let data = &mut data[..(self.end - self.at).min(LONGEST_HEAD) as usize];
        self.image.read(self.devices, self.at, data)?;

        let info = data[0] & 0x1f;
        let mut value = u64::from(info);
        let mut extra = 0;
        if info >= 24 {
            // The others are reserved, or for an indefinite length.
            require(info <= 27)?;
            extra = 1 << (info - 24);
            require(extra < data.len())?;
            value = data[1..=extra]
                .iter()
                .fold(0, |value, byte| value << 8 | u64::from(*byte));
            // It must not fit in the next shorter form.
            require(match extra {
                1 => value >= 24,
                _ => value >> (extra * 4) != 0,
            })?;
        }
        let head = match data[0] >> 5 {
            0 => Head::Uint(value),
            1 => Head::Negative(value),
            2 => Head::Bytes(value),
            4 => Head::Array(value),
            5 => Head::Map(value),
            6 => Head::Tag(value),
            7 => Head::Simple(value),
            _ => return Err(Error::NotAuthenticated),
        };
        self.at += 1 + extra as u32;
        Ok(head)
    }

    /// Read heads that have to be exactly these.
    pub(super) fn expect(&mut self, heads: &[Head]) -> Result<(), Error> {
        for head in heads {
            require(self.head()? == *head)?;
        }
        Ok(())
    }

    /// Read an integer that is not negative.
    pub(super) fn uint(&mut self) -> Result<u64, Error> {
        match self.head()? {
            Head::Uint(value) => Ok(value),
            _ => Err(Error::NotAuthenticated),
        }
    }

    /// The same, for one that has to fit in 32 bits.
    pub(super) fn uint32(&mut self) -> Result<u32, Error> {
        to_u32(self.uint()?)
    }

    /// Read a byte string, and give where the bytes are.
    pub(super) fn bytes(&mut self) -> Result<Range, Error> {
        let Head::Bytes(len) = self.head()? else {
            return Err(Error::NotAuthenticated);
        };
        let len = to_u32(len)?;
        require(len <= self.end - self.at)?;
        let range = Range {
            offset: self.at,
            len,
        };
        self.at += len;
        Ok(range)
    }

    /// The same, for one that has to have this size.
    pub(super) fn bytes_of(&mut self, len: u32) -> Result<Range, Error> {
        let range = self.bytes()?;
        require(range.len == len)?;
        Ok(range)
    }

    /// Read the head of an array, and give how many items it has. That can be
    /// more than there is data for.
    pub(super) fn array(&mut self) -> Result<u32, Error> {
        match self.head()? {
            Head::Array(count) => to_u32(count),
            _ => Err(Error::NotAuthenticated),
        }
    }

    /// Read the head of a map, and give how many pairs it has. That can be more
    /// than there is data for.
    pub(super) fn map(&mut self) -> Result<u32, Error> {
        match self.head()? {
            Head::Map(count) => to_u32(count),
            _ => Err(Error::NotAuthenticated),
        }
    }

    /// Read a byte string that has to have one byte, and give that.
    pub(super) fn byte(&mut self) -> Result<u8, Error> {
        let range = self.bytes_of(1)?;
        let [byte] = self.read(range)?;
        Ok(byte)
    }

    /// Read the start of a range of the same image, which has to have this many
    /// bytes. This does not depend on what has been read so far.
    pub(super) fn read<const LEN: usize>(&self, range: Range) -> Result<[u8; LEN], Error> {
        let mut data = [0; LEN];
        self.image.read(self.devices, range.offset, &mut data)?;
        Ok(data)
    }
}

/// Nothing that does not fit in this is accepted, apart from the sequence
/// number.
fn to_u32(value: u64) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| Error::NotAuthenticated)
}
