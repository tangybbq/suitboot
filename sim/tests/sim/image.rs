// SPDX-License-Identifier: Apache-2.0

//! The image generator.

use sim::{Config, Image, Rng, random_pages};

#[test]
fn letters_stand_for_contents() {
    // The tiny sectored pages are 32 bytes.
    let config = Config::tiny_sectored();
    let image = Image::new(&config, 1, "aba-");
    let pages = image.pages(5);
    assert_eq!(image.data().len(), 128);
    assert_eq!(pages[0], pages[2]);
    assert_ne!(pages[0], pages[1]);
    assert_eq!(pages[3], [0xff; 32]);
    // Beyond the image.
    assert_eq!(pages[4], [0xff; 32]);

    let other = Image::new(&config, 1, "ca").pages(2);
    assert_eq!(other[1], pages[0]);
    assert_ne!(other[0], pages[0]);
    assert_ne!(Image::new(&config, 2, "a").pages(1)[0], pages[0]);
}

#[test]
fn blank_is_the_erased_value() {
    let mut seen = [false; 3];
    for config in Config::all() {
        let blank = Image::new(&config, 1, "-").pages(2).concat();
        assert!(blank.iter().all(|&byte| byte == blank[0]));
        match config.devices()[config.slots().primary().device()].erased_value() {
            Some(erased) => {
                assert_eq!(blank[0], erased);
                seen[usize::from(erased != 0)] = true;
            }
            None => seen[2] = true,
        }
    }
    assert_eq!(seen, [true; 3]);
}

#[test]
fn truncation_leaves_a_partial_page() {
    let config = Config::tiny_sectored();
    let whole = Image::new(&config, 1, "ab");
    let image = whole.clone().truncated(40);
    assert_eq!(image.data(), &whole.data()[..40]);
    let last = &image.pages(2)[1];
    assert_eq!(last[..8], whole.data()[32..40]);
    assert_eq!(last[8..], [0xff; 24]);
    assert_eq!(whole.clone().truncated(100), whole);
}

#[test]
fn random_pages_have_every_feature() {
    let mut rng = Rng::new(1);
    let (mut blank, mut repeated, mut unchanged, mut different) = (0, 0, 0, 0);
    for _ in 0..100 {
        let (old, new) = random_pages(&mut rng, 5, 7);
        assert_eq!((old.len(), new.len()), (5, 7));
        blank += usize::from(new.contains('-'));
        let letters: Vec<char> = new.chars().filter(|&c| c != '-').collect();
        repeated += usize::from((1..letters.len()).any(|i| letters[..i].contains(&letters[i])));
        unchanged += old.chars().zip(new.chars()).filter(|(a, b)| a == b).count();
        different += old.chars().zip(new.chars()).filter(|(a, b)| a != b).count();
    }
    assert!(blank > 10 && repeated > 10 && unchanged > 10 && different > 100);
}
