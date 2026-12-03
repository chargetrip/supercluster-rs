use supercluster::{Item, Options, Supercluster};

fn main() -> Result<(), supercluster::Error> {
    // Load a few points, which are their own coordinates
    let supercluster = Supercluster::load(
        Options::default(),
        vec![[102.0, 0.5], [103.0, 1.0], [104.0, 0.0]],
        |point| Some(*point),
    )?;

    // Get clusters for a given bounding box and zoom level
    for bbox_item in supercluster.clusters([101.0, 0.0, 105.0, 2.0], 2) {
        match bbox_item.item() {
            Item::Cluster(cluster) => {
                let [lng, lat] = cluster.center();

                println!(
                    "Cluster {} with {} points at {lng}, {lat}",
                    cluster.id().get(),
                    cluster.total_count(),
                )
            }
            Item::Point { index, point, .. } => println!("Point {index} at {point:?}"),
        }
    }

    Ok(())
}
