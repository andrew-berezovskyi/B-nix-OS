//! Private checked loans for the ordinary fixed-range owner. The durable
//! publication guard and the driver's three scan sectors stay with the owner.

// Keep the host fixture on the same implementation without importing this
// module's driver-only regression harness a second time.
include!("planner/owner.rs");

#[cfg(test)]
#[path = "planner/tests.rs"]
mod tests;
