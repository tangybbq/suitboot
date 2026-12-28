// SPDX-License-Identifier: Apache-2.0

//! Simulated flash, for testing code that has to survive a power loss.
//!
//! [`SimFlash`] implements [`suitboot::flash::Flash`]. It is stricter than
//! real flash: anything that works only by luck on a real part is reported
//! as a violation. It can also lose power at any point, and then models what
//! the interrupted flash may read as.
//!
//! Devices belong to a [`Board`], which holds what they have in common: the
//! power supply, the number of boots, and the violations found.
//!
//! To test every point at which power can be lost, run once with no limit to
//! find the number of points, and then once with each lower limit:
//!
//! ```
//! use simflash::{Board, Params, Policy, SimFlash, Unstable};
//! use suitboot::flash::{Error, Flash};
//!
//! fn update(flash: &mut dyn Flash) -> Result<(), Error> {
//!     flash.erase(0, 4096)?;
//!     flash.write(0, b"new data")
//! }
//!
//! let run = |limit| {
//!     let board = Board::new(1, Unstable::Varying, Policy::Panic);
//!     let params = Params::new(8192, 4096, 8).unwrap();
//!     let mut flash = SimFlash::new(params, &board);
//!     flash.load(0, b"old data");
//!     board.restart(limit);
//!     (update(&mut flash), board.points())
//! };
//!
//! let (result, points) = run(None);
//! assert_eq!(result, Ok(()));
//! for limit in 0..points {
//!     let (result, _) = run(Some(limit));
//!     assert_eq!(result, Err(Error::PowerLoss));
//!     // Then restart the board, recover, and check the result.
//! }
//! ```

mod board;
mod counter;
mod device;
mod draw;
mod interruption;
mod params;
mod power;
mod violations;

pub use board::{Board, Unstable};
pub use counter::SimCounter;
pub use device::SimFlash;
pub use params::{Params, ParamsError};
pub use power::Point;
pub use violations::Policy;
