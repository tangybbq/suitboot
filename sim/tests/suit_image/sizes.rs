// SPDX-License-Identifier: Apache-2.0

//! Images of different sizes, where nothing past the end of either can be read.
//!
//! The header and the envelope info say how long an image is, so the machine can
//! check every read against that, including those of the metadata. No power is lost
//! here. `sizes_with_losses` has that, for fewer sizes.

use sim::{Config, Image, Machine, Past};
use simflash::Unstable;
use suitboot::table::Sizes;

use crate::check::{system, system_on};
use crate::configs;
use crate::image::{HEADER, Key, body, swap_image};
use crate::system::{Code, System};

on_both! {
    nothing_past_the_end_of_an_image_is_read,
    an_old_image_with_another_size_than_in_the_table_does_not_come_back,
}

/// What happens to the new image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Kept,
    Reverted,
    /// There is no old one to go back to, as it is damaged.
    Replaced,
}

struct Case<'a> {
    system: &'a System,
    old: Image,
    new: Image,
    past: Past,
    end: End,
}

impl Case<'_> {
    /// Boot, and check that it starts the image that it should.
    fn boot(&self, machine: &mut Machine, expected: &Image) {
        let what = format!(
            "{:?}, {:?}, {} to {}: {}",
            self.end,
            self.past,
            self.old.size(),
            self.new.size(),
            self.system.config
        );
        let run = machine.run(None, |machine| {
            assert_eq!(self.system.boot(machine), Ok(HEADER), "{what}");
            Ok(())
        });
        assert_eq!(run, Ok(Ok(())), "{what}");
        assert!(self.system.has(machine, expected.data()), "{what}");
    }

    /// If nothing after the new image is written again, it has to be stable.
    fn stable_past(&self) -> Past {
        match self.past {
            Past::Expected => Past::Garbage,
            past => past,
        }
    }

    fn run(&self) {
        let system = self.system;
        let slot = system.config.slots().primary();
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        let machine = &mut machine;
        system.load(machine, self.old.data());
        self.past.put_after_old(machine, &self.old, &self.new);
        if self.end == End::Replaced {
            // This is in the body, so the header still says how long the image is.
            machine.corrupt(slot, HEADER + 6, 1);
        }
        system.clean_up(machine).unwrap();
        system.download(machine, self.new.data()).unwrap();
        let past = if self.end == End::Replaced {
            self.stable_past()
        } else {
            self.past
        };
        past.put_after_download(machine, system.trailer, &self.old, &self.new);
        machine.limit_reads(system.trailer, self.old.size(), self.new.size());
        if self.end != End::Replaced {
            self.boot(machine, &self.old);
        }
        system.request(machine).unwrap();
        self.boot(machine, &self.new);
        match self.end {
            End::Kept => {
                self.stable_past()
                    .put_after_new(machine, &self.old, &self.new);
                system.confirm(machine).unwrap();
                self.boot(machine, &self.new);
            }
            End::Reverted => {
                self.past.put_after_new(machine, &self.old, &self.new);
                machine.limit_reads_after_test();
                self.boot(machine, &self.old);
                self.boot(machine, &self.old);
            }
            End::Replaced => self.boot(machine, &self.new),
        }
    }
}

fn image(config: &Config, seed: u8, size: usize) -> Image {
    let sign = |len| swap_image(&body(seed, len), &Key::new(1));
    // The metadata takes a few bytes more if the body is large, as its size is in it.
    let most = size - (sign(1).len() - 1);
    let data = (1..=most).rev().map(sign).find(|image| image.len() == size);
    Image::from_data(
        config,
        data.expect("there should be an image of this size"),
        HEADER,
    )
}

fn nothing_past_the_end_of_an_image_is_read(code: Code) {
    for config in configs() {
        let unreadable = config.clone().with_unreadable_erased();
        for config in [config.clone().with_ecc(), unreadable] {
            let system = system_on(code, config);
            let page = system.config.page_size() as usize;
            let smallest = swap_image(&[1], &Key::new(1)).len();
            let largest = system.largest as usize;
            let whole = smallest.next_multiple_of(page);
            let mut sizes = vec![smallest, whole, whole + 1, largest];
            sizes.extend([whole + page - 1, whole + page / 2]);
            sizes.retain(|&size| size <= largest);
            let images = |seed| {
                let images = sizes.iter().map(|&size| image(&system.config, seed, size));
                images.collect::<Vec<_>>()
            };
            let (olds, news) = (images(1), images(2));
            for (old, new) in olds
                .iter()
                .flat_map(|old| news.iter().map(move |new| (old, new)))
            {
                for past in Past::ALL {
                    for end in [End::Kept, End::Reverted, End::Replaced] {
                        let case = Case {
                            system: &system,
                            old: old.clone(),
                            new: new.clone(),
                            past,
                            end,
                        };
                        case.run();
                    }
                }
            }
        }
    }
}

/// The hashes in the table are right, but it says that the old image is a byte longer
/// than its metadata does. A revert would end with something else than was started.
fn an_old_image_with_another_size_than_in_the_table_does_not_come_back(code: Code) {
    for config in configs() {
        let system = system_on(code, config);
        let slots = *system.config.slots();
        let page = system.config.page_size() as usize;
        let smallest = swap_image(&[1], &Key::new(1)).len();
        let size = smallest.next_multiple_of(page) - page / 2;
        let size = size.max(smallest);
        let old = image(&system.config, 1, size);
        let new = image(&system.config, 2, smallest);
        for longer in [0, 1] {
            let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut machine, old.data());
            system.upgrade(&mut machine, new.data()).unwrap();

            // The pages are where they were before the swap.
            let mut other = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut other, old.data());
            system.clean_up(&mut other).unwrap();
            system.download(&mut other, new.data()).unwrap();
            let len = slots.upgrade().size() - system.trailer;
            let trailer = |machine: &Machine| {
                let data = machine.inspect(slots.upgrade(), system.trailer, len);
                data.unwrap()
            };
            let before = trailer(&other);
            let sizes = Sizes::new(old.size() + longer, new.size());
            let buffer = &mut vec![0; page.max(256)];
            (system.code)
                .write_table(&mut other.devices(), &slots, sizes, buffer)
                .unwrap();
            let mut table = trailer(&other);
            let end = (0..table.len()).rfind(|&at| table[at] != before[at]);
            let unit = system.config.devices()[slots.upgrade().device()].write_size();
            table.truncate((end.unwrap() + 1).next_multiple_of(unit as usize));

            assert_eq!(system.boot(&mut machine), Ok(HEADER));
            assert!(system.has(&machine, new.data()));
            machine.load_bytes(slots.upgrade(), system.trailer, &table);
            assert_eq!(system.boot(&mut machine), Ok(HEADER));
            let expected = if longer == 0 { &old } else { &new };
            let what = format!("{longer}: {}", system.config);
            assert!(system.has(&machine, expected.data()), "{what}");
        }
    }
}

/// The image can end where the slot does, or just before a page does.
#[test]
fn an_image_can_have_any_size() {
    let key = Key::new(1);
    for config in configs() {
        let system = system(config);
        let largest = system.largest as usize;
        let smallest = swap_image(&[1], &key).len();
        let most = (largest - smallest).min(200);
        for len in 1..=most {
            let image = swap_image(&body(1, len), &key);
            if image.len() <= largest {
                assert!(crate::check::starts(&system, &image), "{len}");
            }
        }
    }
}
