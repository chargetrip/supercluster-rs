use std::error::Error;

use supercluster::{Item, Options, Supercluster};

fn main() -> Result<(), Box<dyn Error>> {
    // Create supercluster options from a JSON string. The fields it leaves out take their defaults
    let options: Options = serde_json::from_str(r#"{ "radius": 60.0, "max_zoom": 14 }"#)?;

    // Load a few points, which are their own coordinates
    let supercluster = Supercluster::load(
        options,
        vec![[-77.032, 38.913], [-77.033, 38.913], [-77.034, 38.913]],
        |point| Some(*point),
    )?;

    // Get a tile
    for tile_item in supercluster.tile(0, 0, 0) {
        match tile_item.item() {
            Item::Cluster(cluster) => println!("Cluster of {} points", cluster.total_count()),
            Item::Point { point, .. } => println!("Point at {point:?}"),
        }
    }

    Ok(())
}
