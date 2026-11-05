// Fuzz target entry points for cargo-fuzz.
// Each target is a separate binary automatically discovered by cargo-fuzz.

#![no_main]

// Re-export dependencies for fuzz targets
extern crate arbitrary;
extern crate core_crypto;
extern crate libfuzzer_sys;
