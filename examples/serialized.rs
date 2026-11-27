//! Serialize a loaded supercluster and deserialize it, without clustering the points again. The
//! points are ids, so the deserialized supercluster leads back to your own data.

use std::{collections::BTreeMap, error::Error};

use serde::{Deserialize, Serialize};
use supercluster::{Item, Options, Supercluster};

/// The ID of a charging station, which the supercluster holds instead of the station.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct StationId(u32);

/// A charging station.
struct Station {
    name: &'static str,
    lng: f64,
    lat: f64,
}

/// Print the tile of zoom level 0, with the names of the stations its IDs lead to.
fn print_tile(supercluster: &Supercluster<StationId>, stations: &BTreeMap<StationId, Station>) {
    for tile_item in supercluster.tile(0, 0, 0) {
        match tile_item.item() {
            Item::Cluster(cluster) => {
                let names: Vec<_> = tile_item.leaves().map(|id| stations[id].name).collect();

                println!(
                    "  Cluster of {} stations: {:?}",
                    cluster.total_count(),
                    names
                );
            }
            Item::Point { point: id, .. } => println!("  Station {}", stations[id].name),
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    // Your own data, by ID
    let stations = BTreeMap::from([
        (
            StationId(1),
            Station {
                name: "Dam",
                lng: 4.8936,
                lat: 52.3731,
            },
        ),
        (
            StationId(2),
            Station {
                name: "Leidseplein",
                lng: 4.8828,
                lat: 52.3643,
            },
        ),
        (
            StationId(3),
            Station {
                name: "Vondelpark",
                lng: 4.8686,
                lat: 52.3579,
            },
        ),
        (
            StationId(4),
            Station {
                name: "Rotterdam",
                lng: 4.4777,
                lat: 51.9244,
            },
        ),
        (
            StationId(5),
            Station {
                name: "Times Square",
                lng: -73.9855,
                lat: 40.758,
            },
        ),
    ]);

    // Load the IDs. The closure finds where the station of an ID is
    let supercluster = Supercluster::load(
        Options::default(),
        stations.keys().copied().collect(),
        |id| stations.get(id).map(|station| [station.lng, station.lat]),
    )?;

    println!("Loaded:");
    print_tile(&supercluster, &stations);

    // Serialize it, for example to save it to a file
    let bytes = postcard::to_allocvec(&supercluster)?;

    println!("Serialized: {} bytes", bytes.len());

    // Deserialize it, which does not cluster the points again
    let supercluster: Supercluster<StationId> = postcard::from_bytes(&bytes)?;

    println!("Deserialized:");
    print_tile(&supercluster, &stations);

    Ok(())
}
