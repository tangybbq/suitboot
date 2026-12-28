// SPDX-License-Identifier: Apache-2.0

//! What runs the cases for whole images on the Rust.

extern crate std;

use std::vec;
use std::vec::Vec;

use super::*;
use crate::boot::boot;
use crate::command::{Parameters, Synthesized};
use crate::layout::{Layout, Slot};
use crate::pages::{Pages, Reading};

mod cases;

use cases::Rom;

struct System {
    rom: Rom,
    layout: Layout,
}

type Anchor = TrustAnchor;

/// What the front end found in an image that it accepted.
#[derive(Debug)]
struct Opened {
    front_end: FrontEnd,
    content: Content,
    size: u32,
}

fn from_spki(der: &[u8], header_size: u32) -> Option<Anchor> {
    TrustAnchor::from_spki(der, header_size)
}

fn key_id_of(anchor: &Anchor) -> Digest {
    anchor.key_id
}

/// The commands for an image with this content in a format that has none.
fn synthesized(sequence: Sequence, digest: Digest, size: u32) -> Vec<Command> {
    let mut commands = Synthesized::new(sequence, digest, size);
    std::iter::from_fn(|| commands.next()).collect()
}

impl System {
    fn new(image: &[u8]) -> Self {
        let mut rom = Rom::new(image);
        let [primary, upgrade] = rom.slots();
        let layout = Layout::new(&[&mut rom], primary, upgrade).unwrap();
        System { rom, layout }
    }

    fn open(&mut self, anchors: &[Anchor]) -> Result<Opened, Error> {
        let pages = Pages::from_layout(&self.layout).unwrap();
        let image = ImageView::primary(&pages, Reading::Stable);
        assert_eq!(image.size() as usize, self.rom.limit);
        let mut data = vec![0; Buffer::minimum_size(&self.layout) as usize];
        let mut buffer = Buffer::new(&self.layout, &mut data).unwrap();
        let front_end = FrontEnd::open(&[&mut self.rom], &image, anchors, &mut buffer)?;
        Ok(Opened {
            content: front_end.content(),
            size: front_end.size(),
            front_end,
        })
    }

    /// The commands of a sequence, for the image that was opened.
    fn sequence(&mut self, opened: &Opened, sequence: Sequence) -> Vec<Command> {
        let pages = Pages::from_layout(&self.layout).unwrap();
        let image = ImageView::primary(&pages, Reading::Stable);
        let mut data = vec![0; Buffer::minimum_size(&self.layout) as usize];
        let mut buffer = Buffer::new(&self.layout, &mut data).unwrap();
        let mut commands = opened.front_end.commands(sequence);
        let devices: &[&mut dyn Flash] = &[&mut self.rom];
        std::iter::from_fn(|| {
            (opened.front_end)
                .next(&mut commands, devices, &image, false, &mut buffer)
                .unwrap()
        })
        .collect()
    }

    /// The security counter of the image that was opened.
    fn counter(&mut self, opened: &Opened, matches: bool) -> Result<u64, Error> {
        let pages = Pages::from_layout(&self.layout).unwrap();
        let image = ImageView::primary(&pages, Reading::Stable);
        (opened.front_end).counter(&[&mut self.rom], &image, matches)
    }

    /// The security counter of the image that was opened, once it is in the upgrade slot
    /// and matches.
    fn counter_in_upgrade(&mut self, opened: &Opened) -> Result<u64, Error> {
        let pages = Pages::from_layout(&self.layout).unwrap();
        let image = ImageView::requested(&pages);
        (opened.front_end).counter(&[&mut self.rom], &image, true)
    }

    /// Boot, and give where in the image it starts.
    fn boot(&mut self, anchors: &[Anchor]) -> Result<u32, Error> {
        self.rom.limit = self.rom.data.len();
        let mut data = vec![0; Buffer::minimum_size(&self.layout) as usize];
        let mut buffer = Buffer::new(&self.layout, &mut data).unwrap();
        boot(&mut [&mut self.rom], &self.layout, anchors, &mut buffer).map(|start| start.offset())
    }
}
