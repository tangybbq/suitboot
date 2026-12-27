// SPDX-License-Identifier: Apache-2.0

//! Each kind of mistake, at every item of an envelope.
//!
//! The lengths around a change are always made to fit, so that the envelope is
//! refused for that change and not for something else.

use std::format;
use std::string::String;

use super::*;

/// An envelope with one change.
pub(crate) struct Case {
    /// What was changed.
    pub(crate) name: String,
    pub(crate) data: Vec<u8>,
    pub(crate) is_accepted: bool,
}

/// Sizes that no envelope here has.
const HUGE: [u64; 8] = [
    1 << 16,
    (1 << 31) - 1,
    1 << 31,
    (1 << 32) - 1,
    1 << 32,
    (1 << 63) - 1,
    1 << 63,
    u64::MAX,
];

/// Numbers around every limit there is, and every key and command.
fn numbers() -> impl Iterator<Item = u64> {
    let limits = [107, 255, 256, 65535];
    (0..34).chain(limits).chain(HUGE)
}

/// One item of each type, and some that are never good.
fn others() -> Vec<Item> {
    let raw = |bytes: &[u8]| Item::Raw(bytes.to_vec());
    vec![
        Item::Uint(0),
        Item::Negative(0),
        Item::Bytes(vec![]),
        Item::Bytes(vec![0]),
        // Text, which is empty or has one letter.
        raw(&[0x60]),
        raw(&[0x61, b'a']),
        Item::Array(vec![]),
        Item::Array(vec![Item::Uint(0)]),
        Item::Map(vec![]),
        Item::Map(vec![Item::Uint(0), Item::Uint(0)]),
        Item::Tag(1, vec![Item::Uint(0)]),
        // False, true, null, undefined, and one that has no meaning.
        Item::Simple(20),
        Item::Simple(21),
        Item::Simple(22),
        Item::Simple(23),
        Item::Simple(0),
        // Longer forms of some of those.
        raw(&[0xf8, 20]),
        raw(&[0xf8, 21]),
        raw(&[0xf8, 22]),
        raw(&[0xf8, 32]),
        // Floats, with the bits of those numbers too.
        raw(&[0xf9, 0, 0]),
        raw(&[0xf9, 0, 21]),
        raw(&[0xf9, 0, 22]),
        raw(&[0xf9, 0x3e, 0]),
        raw(&[0xfa, 0, 0, 0, 0]),
        raw(&[0xfb, 0, 0, 0, 0, 0, 0, 0, 0]),
        // The end of an indefinite length, and nothing at all.
        raw(&[0xff]),
        raw(&[]),
    ]
}

struct Cases<'a> {
    whole: &'a Item,
    cases: Vec<Case>,
}

impl Cases<'_> {
    fn add(&mut self, name: String, whole: &Item) {
        self.cases.push(Case {
            name,
            data: whole.encode(),
            is_accepted: rules::envelope(whole).is_some(),
        });
    }

    fn replace(&mut self, number: usize, what: &str, new: Item) {
        let name = format!("item {number}: {what}");
        let whole = self.whole.with(number, new);
        self.add(name, &whole);
    }

    /// Encode the item in every wrong way.
    fn break_item(&mut self, number: usize, item: &Item) {
        let Some((value, width)) = item.number() else {
            return;
        };
        let mut mistakes: Vec<_> = [1, 2, 4, 8]
            .into_iter()
            .filter(|longer| *longer > width)
            .map(Mistake::Width)
            .chain([28, 29, 30, 31].map(Mistake::Reserved))
            .collect();
        if matches!(item, Item::Bytes(_) | Item::Wrap(_)) || !item.inner().is_empty() {
            mistakes.push(Mistake::Indefinite);
        }
        if matches!(
            item,
            Item::Bytes(_) | Item::Wrap(_) | Item::Array(_) | Item::Map(_)
        ) {
            // By two, the number of items in a sequence is still even.
            let near = [-2, -1, 1, 2].map(|by| value.checked_add_signed(by));
            let counts = near.into_iter().flatten().chain(HUGE);
            mistakes.extend(counts.map(Mistake::Count));
        }
        if let Item::Wrap(_) = item {
            let extra: [&[u8]; 5] = [&[0], &[0xf6], &[0xff], &[0x80], &[0, 0]];
            mistakes.extend(extra.map(Mistake::Extra));
            mistakes.extend((1..=value as usize).map(Mistake::Cut));
        }
        for mistake in mistakes {
            let what = format!("{mistake:?}");
            self.replace(number, &what, Item::Broken(vec![item.clone()], mistake));
        }
    }

    /// Put something else in its place.
    fn change_item(&mut self, number: usize, item: &Item) {
        for other in others() {
            self.replace(number, &format!("{other:?}"), other);
        }
        for depth in [2, 9, 40, 1000, 20000] {
            for one in [&[0x81][..], &[0xa1, 0], &[0xc1], &[0x5f]] {
                let mut data = one.repeat(depth);
                data.push(0);
                self.replace(number, &format!("{depth} of {one:x?}"), Item::Raw(data));
            }
        }
        self.replace(number, "a tag", Item::Tag(1, vec![item.clone()]));
        self.replace(number, "a string", Item::Wrap(vec![item.clone()]));
        match item {
            Item::Uint(_) | Item::Negative(_) => {
                for value in numbers() {
                    self.replace(number, &format!("{value}"), Item::Uint(value));
                    self.replace(number, &format!("-1 - {value}"), Item::Negative(value));
                }
            }
            Item::Tag(_, inner) => {
                for tag in numbers() {
                    self.replace(number, &format!("tag {tag}"), Item::Tag(tag, inner.clone()));
                }
                self.replace(number, "no tag", inner[0].clone());
            }
            Item::Bytes(bytes) => {
                let mut longer = bytes.clone();
                longer.push(0);
                self.replace(number, "one byte more", Item::Bytes(longer));
                let shorter = bytes[1..].to_vec();
                self.replace(number, "one byte less", Item::Bytes(shorter));
                for value in [0, 1, 2, 0xff] {
                    let mut other = bytes.clone();
                    other[0] = value;
                    self.replace(number, &format!("starts with {value}"), Item::Bytes(other));
                }
            }
            _ => {}
        }
    }

    /// Change the members of a map.
    fn change_map(&mut self, number: usize, items: &[Item]) {
        let mut change = |what: String, edit: &dyn Fn(&mut Vec<Item>)| {
            let mut items = items.to_vec();
            edit(&mut items);
            self.replace(number, &what, Item::Map(items));
        };
        for at in (0..items.len()).step_by(2) {
            let pair = [items[at].clone(), items[at + 1].clone()];
            change(format!("member at {at} removed"), &|items| {
                items.drain(at..at + 2);
            });
            for to in (0..=items.len()).step_by(2) {
                change(format!("member at {at} again at {to}"), &|items| {
                    items.splice(to..to, pair.clone());
                });
                if to < items.len() && to != at {
                    change(format!("members at {at} and {to} swapped"), &|items| {
                        items.swap(at, to);
                        items.swap(at + 1, to + 1);
                    });
                }
            }
        }
        // Every key that is not there yet, where it belongs.
        let is_before = |item: &Item, key| matches!(item, Item::Uint(value) if *value < key);
        for key in numbers().filter(|key| !items.iter().step_by(2).any(|i| *i == Item::Uint(*key)))
        {
            let to = 2
                * (items.iter().step_by(2))
                    .take_while(|item| is_before(item, key))
                    .count();
            for value in [
                Item::Uint(0),
                Item::Bytes(vec![0x80]),
                Item::Wrap(vec![Item::Array(vec![Item::Uint(3), Item::Uint(15)])]),
            ] {
                change(format!("key {key} with {value:?}"), &|items| {
                    items.splice(to..to, [Item::Uint(key), value.clone()]);
                });
            }
        }
        for key in [
            Item::Negative(0),
            Item::Bytes(vec![0]),
            Item::Raw(vec![0x61, b'a']),
        ] {
            change(format!("key {key:?}"), &|items| {
                items.extend([key.clone(), Item::Uint(0)]);
            });
        }
    }

    /// Change what is in an array, one item at a time and then two, which is a
    /// command and its argument.
    fn change_array(&mut self, number: usize, items: &[Item]) {
        let mut change = |what: String, edit: &dyn Fn(&mut Vec<Item>)| {
            let mut items = items.to_vec();
            edit(&mut items);
            self.replace(number, &what, Item::Array(items));
        };
        for size in [1, 2] {
            for at in (0..=items.len() - size.min(items.len())).step_by(size) {
                let some = items[at..items.len().min(at + size)].to_vec();
                change(format!("{size} at {at} removed"), &|items| {
                    items.drain(at..at + some.len());
                });
                change(format!("{size} at {at} twice"), &|items| {
                    items.splice(at..at, some.clone());
                });
                change(format!("{size} at {at} moved to the end"), &|items| {
                    items.drain(at..at + some.len());
                    items.extend(some.clone());
                });
            }
        }
        for item in [
            Item::Uint(0),
            Item::Simple(22),
            Item::Bytes(vec![0]),
            Item::Array(vec![]),
        ] {
            for at in [0, items.len()] {
                change(format!("{item:?} added at {at}"), &|items| {
                    items.insert(at, item.clone());
                });
            }
        }
        // Every command, with arguments that are good for some.
        for command in numbers().map(Item::Uint).chain([Item::Negative(0)]) {
            for argument in [
                Item::Uint(0),
                Item::Uint(1),
                Item::Uint(2),
                Item::Uint(15),
                Item::Uint(16),
                Item::Simple(21),
                Item::Array(vec![Item::Uint(0)]),
                Item::Map(vec![Item::Uint(14), Item::Uint(1)]),
                Item::Map(vec![Item::Uint(22), Item::Uint(2)]),
            ] {
                for at in [0, items.len()] {
                    change(
                        format!("{command:?} {argument:?} added at {at}"),
                        &|items| {
                            items.splice(at..at, [command.clone(), argument.clone()]);
                        },
                    );
                }
            }
        }
    }
}

/// Make every case for an envelope.
pub(crate) fn cases(whole: &Item) -> Vec<Case> {
    let mut cases = Cases {
        whole,
        cases: Vec::new(),
    };
    for (number, item) in whole.all().into_iter().enumerate() {
        cases.break_item(number, item);
        cases.change_item(number, item);
        match item {
            Item::Map(items) => cases.change_map(number, items),
            Item::Array(items) => cases.change_array(number, items),
            _ => {}
        }
    }
    cases.cases
}
