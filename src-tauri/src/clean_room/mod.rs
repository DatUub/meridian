//! Isolated clean-room preflight and crash classification.
//!
//! Written from `docs/clean-room-spec.md`, OS/API semantics, `runner/CONTRACT.md`,
//! Gate Rubric v3, and Meridian's `KvReceipt` / `frames.csv` contracts.
//! This module is not wired over the existing preflight, flight, or audit paths.

#![allow(dead_code)]

mod capability;
mod capture;
mod crash;
mod preflight;
mod receipt;

#[cfg(test)]
mod tests;
