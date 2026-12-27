// SPDX-License-Identifier: Apache-2.0

//! What has to be accepted, as rules for a tree of items. The verdict for a
//! change comes from here, unless the change is to how an item is encoded. Then
//! it is always refused.
//!
//! Each function gives `None` for what has to be refused.

use super::*;

fn require(holds: bool) -> Option<()> {
    holds.then_some(())
}

/// The one item in a byte string.
fn unwrap(item: &Item) -> Option<&Item> {
    match item {
        Item::Wrap(items) => match items.as_slice() {
            [item] => Some(item),
            _ => None,
        },
        _ => None,
    }
}

fn array(item: &Item) -> Option<&[Item]> {
    match item {
        Item::Array(items) => Some(items),
        _ => None,
    }
}

/// The keys and values of a map, whose keys have to be numbers in order.
fn map(item: &Item) -> Option<Vec<(u64, &Item)>> {
    let Item::Map(items) = item else { return None };
    let mut members: Vec<(u64, &Item)> = Vec::new();
    for pair in items.chunks(2) {
        let [Item::Uint(key), value] = pair else {
            return None;
        };
        require(members.last().is_none_or(|(last, _)| last < key))?;
        members.push((*key, value));
    }
    Some(members)
}

fn is_bytes(item: &Item, len: usize) -> Option<()> {
    require(matches!(item, Item::Bytes(bytes) if bytes.len() == len))
}

fn digest(item: &Item) -> Option<()> {
    let [algorithm, bytes] = array(unwrap(item)?)? else {
        return None;
    };
    require(*algorithm == Item::Negative(15))?;
    is_bytes(bytes, 32)
}

fn sign1(item: &Item) -> Option<()> {
    let Item::Tag(18, items) = item else {
        return None;
    };
    let [protected, unprotected, payload, signature] = array(&items[0])? else {
        return None;
    };
    let [(1, Item::Negative(8))] = map(unwrap(protected)?)?[..] else {
        return None;
    };
    let [(4, kid)] = map(unprotected)?[..] else {
        return None;
    };
    is_bytes(kid, 32)?;
    require(*payload == Item::Simple(22))?;
    is_bytes(signature, 64)
}

fn parameters(item: &Item, components: u64) -> Option<()> {
    let members = map(item)?;
    require(!members.is_empty())?;
    for (key, value) in members {
        match (key, value) {
            (3, value) => digest(value)?,
            (14, Item::Uint(size)) => require(*size < 1 << 32)?,
            (22, Item::Uint(source)) => require(*source < components)?,
            _ => return None,
        }
    }
    Some(())
}

fn sequence(item: &Item, components: u64) -> Option<()> {
    let items = array(unwrap(item)?)?;
    require(!items.is_empty())?;
    require(components == 1 || items[0] == Item::Uint(12))?;
    for command in items.chunks(2) {
        match command {
            [Item::Uint(12), Item::Uint(index)] => require(*index < components)?,
            [Item::Uint(12), Item::Simple(21)] => {}
            [Item::Uint(20), argument] => parameters(argument, components)?,
            [Item::Uint(3 | 23 | 31), Item::Uint(0..=15)] => {}
            _ => return None,
        }
    }
    Some(())
}

/// Give how many components there are.
fn common(item: &Item) -> Option<u64> {
    let [(2, components), (4, shared)] = map(unwrap(item)?)?[..] else {
        return None;
    };
    let components = array(components)?;
    require(components.len() == 1 || components.len() == 2)?;
    for (index, component) in components.iter().enumerate() {
        let name = [Item::Bytes(vec![0]), Item::Bytes(vec![index as u8])];
        require(array(component)? == name)?;
    }
    sequence(shared, components.len() as u64)?;
    Some(components.len() as u64)
}

fn manifest(item: &Item) -> Option<()> {
    let members = map(unwrap(item)?)?;
    let [
        (1, Item::Uint(1)),
        (2, Item::Uint(_)),
        (3, shared),
        ref optional @ ..,
    ] = members[..]
    else {
        return None;
    };
    let components = common(shared)?;
    for (key, value) in optional {
        match key {
            6 => {
                let parts = array(unwrap(value)?)?;
                let is_integer = |part| matches!(part, &Item::Uint(_) | &Item::Negative(_));
                require(!parts.is_empty() && parts.iter().all(is_integer))?;
            }
            // This can have anything in it, but not nothing.
            16 => match value {
                Item::Bytes(bytes) => require(!bytes.is_empty())?,
                Item::Wrap(_) => {}
                _ => return None,
            },
            7 | 9 | 20 => sequence(value, components)?,
            _ => return None,
        }
    }
    Some(())
}

/// The rules for a whole envelope.
pub(crate) fn envelope(item: &Item) -> Option<()> {
    let Item::Tag(107, items) = item else {
        return None;
    };
    let [(2, authentication), (3, inner)] = map(&items[0])?[..] else {
        return None;
    };
    let [signed, signature] = array(unwrap(authentication)?)? else {
        return None;
    };
    digest(signed)?;
    sign1(unwrap(signature)?)?;
    manifest(inner)
}
