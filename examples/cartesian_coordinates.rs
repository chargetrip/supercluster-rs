use supercluster::{CoordinateSystem, DataRange, Item, Options, Supercluster};

fn main() -> Result<(), supercluster::Error> {
    // Set the configuration settings for Cartesian coordinates
    let options = Options::builder()
        .coordinate_system(CoordinateSystem::Cartesian {
            range: DataRange::new(0.0, 0.0, 2.0, 2.0),
        })
        .build()?;

    // Load a few points, which are their own coordinates
    let supercluster = Supercluster::load(
        options,
        vec![[0.0, 0.0], [0.01, 0.01], [2.0, 2.0]],
        |point| Some(*point),
    )?;

    // Get a tile
    for tile_item in supercluster.tile(0, 0, 0) {
        match tile_item.item() {
            Item::Cluster(cluster) => {
                let [x, y] = cluster.center();

                println!("Cluster of {} points at {x}, {y}", cluster.total_count());
            }
            Item::Point { point, .. } => println!("Point at {point:?}"),
        }
    }

    Ok(())
}
