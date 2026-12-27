// SPDX-License-Identifier: Apache-2.0

//! CBOR as a tree of items, to change one and encode the rest around it. This
//! can make every mistake that the decoder has to refuse.

// This is for `Vec`, which only `sim` has without it.
#[allow(unused_imports)]
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Uint(u64),
    /// The integer that is this much less than -1.
    Negative(u64),
    Bytes(Vec<u8>),
    /// A byte string with an item in it.
    Wrap(Vec<Item>),
    Array(Vec<Item>),
    /// Each key, and then its value.
    Map(Vec<Item>),
    /// A tag, and the item that has it.
    Tag(u64, Vec<Item>),
    Simple(u8),
    /// Bytes that are put here as they are.
    Raw(Vec<u8>),
    /// An item that is encoded with a mistake.
    Broken(Vec<Item>, Mistake),
}

/// What to do wrong. The lengths around it are still right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mistake {
    /// Use this many bytes for the number, instead of the fewest.
    Width(usize),
    /// Say that it has this many bytes, items or pairs.
    Count(u64),
    /// Use one of the lengths that are reserved.
    Reserved(u8),
    /// Leave the length out, and mark the end instead.
    Indefinite,
    /// Add this after what is in a byte string.
    Extra(&'static [u8]),
    /// Leave out this much at the end of what is in a byte string.
    Cut(usize),
}

/// How many bytes of a head the shortest form has after the first.
fn shortest(value: u64) -> usize {
    match value {
        0..24 => 0,
        24..0x100 => 1,
        0x100..0x1_0000 => 2,
        0x1_0000..0x1_0000_0000 => 4,
        _ => 8,
    }
}

fn head(major: u8, value: u64, width: usize) -> Vec<u8> {
    let info = match width {
        0 => value as u8,
        width => 24 + width.ilog2() as u8,
    };
    let mut head = vec![major << 5 | info];
    head.extend(&value.to_be_bytes()[8 - width..]);
    head
}

pub(crate) fn encode_all(items: &[Item]) -> Vec<u8> {
    items.iter().flat_map(Item::encode).collect()
}

impl Item {
    /// The type, the number in the head, and what comes after the head. It is
    /// `None` for what is already encoded.
    fn parts(&self) -> Option<(u8, u64, Vec<u8>)> {
        let string = |bytes: Vec<u8>| (2, bytes.len() as u64, bytes);
        Some(match self {
            Item::Uint(value) => (0, *value, vec![]),
            Item::Negative(value) => (1, *value, vec![]),
            Item::Bytes(bytes) => string(bytes.clone()),
            Item::Wrap(items) => string(encode_all(items)),
            Item::Array(items) => (4, items.len() as u64, encode_all(items)),
            Item::Map(items) => (5, items.len() as u64 / 2, encode_all(items)),
            Item::Tag(tag, items) => (6, *tag, encode_all(items)),
            Item::Simple(_) | Item::Raw(_) | Item::Broken(..) => return None,
        })
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        match self {
            Item::Simple(value) => vec![7 << 5 | value],
            Item::Raw(bytes) => bytes.clone(),
            Item::Broken(item, mistake) => item[0].encode_wrong(mistake),
            _ => {
                let (major, value, contents) = self.parts().unwrap();
                [head(major, value, shortest(value)), contents].concat()
            }
        }
    }

    fn encode_wrong(&self, mistake: &Mistake) -> Vec<u8> {
        let (major, value, mut contents) = self.parts().unwrap();
        let start = match *mistake {
            Mistake::Width(width) => head(major, value, width),
            Mistake::Count(count) => head(major, count, shortest(count)),
            Mistake::Reserved(info) => vec![major << 5 | info],
            Mistake::Indefinite => {
                if major == 2 {
                    contents = Item::Bytes(contents).encode();
                }
                contents.push(0xff);
                vec![major << 5 | 31]
            }
            Mistake::Extra(extra) => {
                contents.extend(extra);
                return Item::Bytes(contents).encode();
            }
            Mistake::Cut(cut) => {
                contents.truncate(contents.len() - cut);
                return Item::Bytes(contents).encode();
            }
        };
        [start, contents].concat()
    }

    /// The number in the head, and how many bytes the shortest form of it has
    /// after the first. It is `None` if the item has no head to break.
    pub(crate) fn number(&self) -> Option<(u64, usize)> {
        let (_, value, _) = self.parts()?;
        Some((value, shortest(value)))
    }

    /// The items that are directly in this one.
    pub(crate) fn inner(&self) -> &[Item] {
        match self {
            Item::Wrap(items) | Item::Array(items) | Item::Map(items) | Item::Tag(_, items) => {
                items
            }
            _ => &[],
        }
    }

    fn inner_mut(&mut self) -> &mut [Item] {
        match self {
            Item::Wrap(items) | Item::Array(items) | Item::Map(items) | Item::Tag(_, items) => {
                items
            }
            _ => &mut [],
        }
    }

    /// Every item, from the outside to the inside, and in order. This one is
    /// the first.
    pub(crate) fn all(&self) -> Vec<&Item> {
        let mut all = vec![self];
        all.extend(self.inner().iter().flat_map(Item::all));
        all
    }

    /// Put `new` in the place of the item with this number in [`Item::all`].
    pub(crate) fn with(&self, number: usize, new: Item) -> Item {
        let mut whole = self.clone();
        let mut left = number;
        *whole.find(&mut left).expect("there is no such item") = new;
        whole
    }

    fn find(&mut self, left: &mut usize) -> Option<&mut Item> {
        if *left == 0 {
            return Some(self);
        }
        *left -= 1;
        (self.inner_mut().iter_mut()).find_map(|item| item.find(left))
    }
}
