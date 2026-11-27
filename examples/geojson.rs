use std::error::Error;

use geojson::{Feature, Geometry, JsonObject, JsonValue};
use supercluster::{Options, Supercluster};

/// Create a point feature with a name.
fn create_point(lng: f64, lat: f64, name: &str) -> Feature {
    let mut properties = JsonObject::new();

    properties.insert("name".to_string(), JsonValue::from(name));

    Feature {
        geometry: Some(Geometry::new_point([lng, lat])),
        properties: Some(properties),
        ..Default::default()
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    // Create a few points as GeoJSON features
    let features = vec![
        create_point(102.0, 0.5, "Point 1"),
        create_point(103.0, 1.0, "Point 2"),
        create_point(104.0, 0.0, "Point 3"),
        create_point(-77.0, 38.9, "Point 4"),
    ];

    // Load the features into a new supercluster
    let supercluster = Supercluster::load_features(Options::default(), features)?;

    // Get a tile, and write it as GeoJSON without copying the features
    let tile = supercluster.tile(0, 0, 0);

    println!("{}", serde_json::to_string(&tile.as_feature_collection())?);

    Ok(())
}
