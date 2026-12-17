//! Each subscribed feed's icon, as offprint's own small PNG.

pub mod image;
pub mod links;

/// The side of a stored icon. The web sidebar draws icons at 16 CSS px, so 64 px stays sharp up to 4x.
pub const TARGET_PX: u32 = 64;
