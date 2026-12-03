//! Run it with `cargo run --example tracing --features tracing` to see what a load reports. An
//! application that only uses the `log` crate sees the same as log records.

use supercluster::{Options, Supercluster};

fn main() -> Result<(), supercluster::Error> {
    // Print every event of the supercluster, down to the trace level
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .init();

    // Load a few points. A point without coordinates is left out, and the summary of the load
    // counts it
    let points = vec![
        Some([-77.032, 38.913]),
        Some([-77.033, 38.913]),
        Some([-77.034, 38.913]),
        None,
    ];
    let supercluster = Supercluster::load(Options::default(), points, |point| *point)?;

    // Querying does not log anything
    let _ = supercluster.tile(0, 0, 0);

    Ok(())
}
