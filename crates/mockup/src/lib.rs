//! Clothing mock-ups. A [`Garment`] is a triangle mesh in centimeters (y up, the front facing +z)
//! whose corners also know their place on a flat panel, seen from the outside. Artwork is placed on
//! the flat panels, so it follows every fold by itself, and [`Garment::slides`] carry it over seams.
//!
//! - [`cut`] draws the panels of the built-in garments, [`drape`] sews and drapes them;
//! - [`model`] slices a loaded 3D model into panels and lays them flat;
//! - [`file`](mod@file) reads garment files a person has on their own computer;
//! - [`render`] draws a garment, or its panels, with cloth, light and prints.
//!
//! Standalone: no workspace dependencies.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod cut;
pub mod drape;
pub mod file;
pub mod math;
pub mod mesh;
pub mod model;
pub mod render;

pub use cut::{Fit, Kind};
pub use math::{V2, V3};
pub use mesh::{Garment, Panel, Slide, Vertex};
pub use render::{Art, Camera, Fabric, Look, Picture, Print, View};

/// Runs `f` on every chunk of `len`, with its index, on all cores where there are threads.
pub(crate) fn each_chunk<T: Send>(v: &mut [T], len: usize, f: impl Fn(usize, &mut [T]) + Sync + Send) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        v.par_chunks_mut(len.max(1)).enumerate().for_each(|(i, c)| f(i, c));
    }
    #[cfg(target_arch = "wasm32")]
    v.chunks_mut(len.max(1)).enumerate().for_each(|(i, c)| f(i, c));
}

#[cfg(test)]
mod tests;
