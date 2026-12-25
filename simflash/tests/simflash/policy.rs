// SPDX-License-Identifier: Apache-2.0

//! Recording violations. That each kind is recorded is checked along with
//! the violations themselves.

use std::process::Command;

use simflash::{Board, Policy, SimFlash, Unstable};
use suitboot::flash::{Error, Flash};

use crate::common::{RECORD, sectored};

#[test]
fn keeps_the_first_violation() {
    let board = Board::new(1, Unstable::Varying, RECORD);
    let mut flash = SimFlash::new(sectored(), &board);
    assert_eq!(flash.erase(1, 64), Err(Error::Device));
    assert_eq!(flash.write(256, &[0; 8]), Err(Error::Device));
    board.restart(None);
    assert_eq!(board.violations(), 2);
    let message = board.first_violation().unwrap();
    assert_eq!(message, "erase of 64 bytes at 0x1 is not aligned to 64");
    // The device still works.
    flash.write(0, &[1; 8]).unwrap();
}

#[test]
fn tolerates_some_calls_after_each_loss() {
    let board = Board::new(1, Unstable::Varying, RECORD);
    let mut flash = SimFlash::new(sectored(), &board);
    // More than the three allowed in total, but not after any one loss.
    for _ in 0..3 {
        board.restart(Some(0));
        for _ in 0..4 {
            assert_eq!(flash.erase(0, 64), Err(Error::PowerLoss));
        }
    }
    assert_eq!(board.violations(), 9);
}

/// Set in the process that is expected to abort.
const CHILD: &str = "SIMFLASH_TEST_ABORT";

#[test]
fn aborts_a_caller_that_loops() {
    if std::env::var_os(CHILD).is_some() {
        let policy = Policy::Record {
            calls_after_loss: 5,
        };
        let board = Board::new(1, Unstable::Varying, policy);
        let mut flash = SimFlash::new(sectored(), &board);
        board.restart(Some(0));
        for call in 0.. {
            // The first of these is the one that is interrupted.
            assert!(call <= 6, "should have aborted");
            if call == 6 {
                print_uncaptured("the next call aborts\n");
            }
            let _ = flash.erase(0, 64);
        }
    }

    // An abort ends the process, so it needs one of its own.
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "policy::aborts_a_caller_that_loops"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    // Exactly the allowed number of calls came before it.
    assert!(stderr.contains("the next call aborts"), "{stderr}");
    assert!(stderr.contains("more than 5 calls"), "{stderr}");
    assert!(stderr.contains("erase of 64 bytes at 0x0"), "{stderr}");
}

/// Print where the test harness will not capture it, as it is lost if the
/// process aborts.
fn print_uncaptured(message: &str) {
    use std::io::Write;
    std::io::stderr().write_all(message.as_bytes()).unwrap();
}
