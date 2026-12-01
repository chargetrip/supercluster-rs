#![cfg(feature = "geojson")]

mod common;

use common::{
    get_data_range, load_cartesian, load_places, load_tile_places, load_tile_places_with_min_5,
};
use std::fs;

use geojson::{feature::Id, Feature, FeatureCollection, Geometry, JsonObject, JsonValue};
use supercluster::{ClusterId, CoordinateSystem, DataRange, Error, Item, Options, Supercluster};

/// Create the options most tests use: a radius of 40, an extent of 512 and a maximum zoom of 16.
fn create_options() -> Options {
    Options::builder()
        .radius(40.0)
        .extent(512)
        .min_points(2)
        .max_zoom(16)
        .coordinate_system(CoordinateSystem::LngLat)
        .build()
        .unwrap()
}

/// Create the options of the tests with a low maximum zoom.
fn create_options_with_low_max_zoom() -> Options {
    Options::builder()
        .radius(60.0)
        .extent(256)
        .min_points(2)
        .max_zoom(4)
        .coordinate_system(CoordinateSystem::LngLat)
        .build()
        .unwrap()
}

/// The bounding box of the whole world.
const WORLD: [f64; 4] = [-180.0, -90.0, 180.0, 90.0];

/// Load the places with the options.
fn load_supercluster(options: Options) -> Supercluster<Feature> {
    Supercluster::load_features(options, load_places()).unwrap()
}

/// Get the number of points a child holds.
fn get_point_count(item: &Item<'_, Feature>) -> usize {
    match item {
        Item::Cluster(cluster) => cluster.total_count() as usize,
        Item::Point { .. } => 1,
    }
}

/// Get the ID of the cluster at `zoom` that holds the place named `name`. The tests find a cluster
/// by a place in it, because the fixtures number their clusters another way, and the clusters of
/// a zoom level come in no set order.
fn get_cluster_id(supercluster: &Supercluster<Feature>, zoom: u8, name: &str) -> ClusterId {
    let id = supercluster
        .clusters(WORLD, zoom)
        .into_iter()
        .find_map(|bbox_item| match bbox_item.item() {
            Item::Cluster(cluster)
                if supercluster
                    .leaves(cluster.id())
                    .unwrap()
                    .iter()
                    .any(|place| place.property("name").unwrap() == name) =>
            {
                Some(cluster.id())
            }
            _ => None,
        });

    assert!(
        id.is_some(),
        "expected a cluster with {name} at zoom level {zoom}"
    );

    id.unwrap()
}

/// The clusters the tests check: their zoom level and a place in them. The fixtures have the IDs
/// 164, 196, 581, 1157 and 4134 for them.
const CLUSTERS: [(u8, &str); 5] = [
    (0, "Cape Cod"),
    (0, "Salto Angel"),
    (0, "Cabo Tres Puntas"),
    (0, "Cape Hope"),
    (0, "Ponta de Jericoacoara"),
];

/// Remove the IDs of the clusters, which this crate numbers another way than the fixtures, and
/// sort the features, because the items of a tile come in no set order. Everything else must
/// match.
fn without_cluster_ids(features: Vec<Feature>) -> Vec<String> {
    let mut features: Vec<String> = features
        .into_iter()
        .map(|mut feature| {
            if feature.contains_property("cluster") {
                feature.id = None;
                feature.remove_property("cluster_id");
            }

            feature.to_string()
        })
        .collect();

    features.sort_unstable();
    features
}

/// Check that the ID of every cluster feature finds the cluster, with as many points as the
/// feature says.
fn assert_cluster_ids_find_their_clusters(
    supercluster: &Supercluster<Feature>,
    features: &[Feature],
) {
    for feature in features {
        let Some(id) = feature.property("cluster_id") else {
            continue;
        };
        let id = ClusterId::new(id.as_u64().unwrap() as u32);
        let point_count = feature.property("point_count").unwrap().as_u64().unwrap();

        assert_eq!(feature.id, Some(Id::Number(id.get().into())));
        assert_eq!(supercluster.leaves(id).unwrap().len() as u64, point_count);
    }
}

#[test]
fn test_tile() {
    let places_tile = load_tile_places();
    let supercluster = load_supercluster(create_options());
    let tile = supercluster.tile(0, 0, 0).to_feature_collection();

    assert_eq!(tile.features.len(), places_tile.features.len());
    assert_cluster_ids_find_their_clusters(&supercluster, &tile.features);
    assert_eq!(
        without_cluster_ids(tile.features),
        without_cluster_ids(places_tile.features)
    );
}

#[test]
fn test_tile_as_feature_collection() {
    let supercluster = load_supercluster(create_options());

    // A tile of clusters, and one of points with all their properties
    for tile in [
        supercluster.tile(0, 0, 0),
        supercluster.with_cluster_max_zoom(0).tile(1, 0, 0),
    ] {
        let json = serde_json::to_string(&tile.as_feature_collection()).unwrap();

        assert_eq!(
            serde_json::from_str::<FeatureCollection>(&json).unwrap(),
            tile.to_feature_collection()
        );
    }
}

#[test]
fn test_as_feature_collection_writes_the_geometries_of_the_fixture() {
    let supercluster = load_supercluster(create_options());
    let json = serde_json::to_value(supercluster.tile(0, 0, 0).as_feature_collection()).unwrap();
    let fixture: JsonValue =
        serde_json::from_str(&fs::read_to_string("./tests/common/places-tile-0-0-0.json").unwrap())
            .unwrap();
    let geometries = |collection: &JsonValue| -> Vec<String> {
        let mut geometries: Vec<String> = collection["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|feature| feature["geometry"].to_string())
            .collect();

        // The items of a tile come in no set order
        geometries.sort_unstable();
        geometries
    };

    // The fixture has whole numbers, which read back as integers, not floats
    assert_eq!(geometries(&json), geometries(&fixture));
}

#[test]
fn test_tile_not_found() {
    let supercluster = load_supercluster(create_options());

    assert!(supercluster.tile(10, 10, 10).is_empty());
}

#[test]
fn test_tile_with_cluster_max_zoom() {
    let supercluster = load_supercluster(create_options());
    let mut clustered = 0;
    let mut unclustered = 0;

    for x in 0..4 {
        for y in 0..4 {
            let tile = supercluster.tile(2, x, y);

            clustered += tile.items.len();

            // Above the maximum zoom level to cluster on, all that is left are the points
            let tile = supercluster.with_cluster_max_zoom(1).tile(2, x, y);

            assert!(tile
                .items
                .iter()
                .all(|tile_item| matches!(tile_item.item(), Item::Point { .. })));

            unclustered += tile.items.len();
        }
    }

    assert!(clustered > 0);
    assert!(unclustered > clustered);
}

#[test]
fn test_generate_clusters_with_min_points() {
    let places_tile = load_tile_places_with_min_5();

    let options = Options::builder()
        .radius(40.0)
        .extent(512)
        .min_points(5)
        .max_zoom(16)
        .coordinate_system(CoordinateSystem::LngLat)
        .build()
        .unwrap();
    let supercluster = load_supercluster(options);
    let tile = supercluster.tile(0, 0, 0).to_feature_collection();

    assert_eq!(tile.features.len(), places_tile.features.len());
    assert_cluster_ids_find_their_clusters(&supercluster, &tile.features);
    assert_eq!(
        without_cluster_ids(tile.features),
        without_cluster_ids(places_tile.features)
    );
}

#[test]
fn test_children() {
    let supercluster = load_supercluster(create_options());

    let point_counts: Vec<usize> = supercluster
        .children(get_cluster_id(&supercluster, 0, "Cape Cod"))
        .unwrap()
        .map(|item| get_point_count(&item))
        .collect();

    assert_eq!(point_counts, vec![6, 7, 2, 1]);
}

#[test]
fn test_children_of_unknown_cluster() {
    let supercluster = load_supercluster(create_options());

    assert!(matches!(
        supercluster.children(ClusterId::new(100000)),
        Err(Error::ClusterNotFound)
    ));
}

#[test]
fn test_cluster_expansion_zoom() {
    let supercluster = load_supercluster(create_options());

    let expansion_zooms: Vec<u8> = CLUSTERS
        .iter()
        .map(|&(zoom, name)| {
            supercluster
                .cluster_expansion_zoom(get_cluster_id(&supercluster, zoom, name))
                .unwrap()
        })
        .collect();

    assert_eq!(expansion_zooms, vec![1, 1, 2, 2, 3]);
}

#[test]
fn test_cluster_expansion_zoom_for_max_zoom() {
    let supercluster = load_supercluster(create_options_with_low_max_zoom());

    // The fixtures have the ID 2504 for this cluster
    let cluster_id = get_cluster_id(&supercluster, 4, "Ebon");

    assert_eq!(supercluster.cluster_expansion_zoom(cluster_id), Ok(5));
}

#[test]
fn test_filtered_cluster_expansion_zoom_accepting_all() {
    let supercluster = load_supercluster(create_options());

    for (zoom, name) in CLUSTERS {
        let cluster_id = get_cluster_id(&supercluster, zoom, name);

        assert_eq!(
            supercluster
                .with_filter(supercluster.filter(|_| true))
                .unwrap()
                .cluster_expansion_zoom(cluster_id),
            supercluster.cluster_expansion_zoom(cluster_id)
        );
    }
}

#[test]
fn test_cluster_expansion_zoom_with_cluster_max_zoom() {
    let supercluster = load_supercluster(create_options_with_low_max_zoom());
    let cluster_id = get_cluster_id(&supercluster, 4, "Ebon");

    // Below the maximum zoom of 4, the given zoom level caps where the cluster expands.
    assert_eq!(
        supercluster
            .with_cluster_max_zoom(2)
            .cluster_expansion_zoom(cluster_id),
        Ok(3)
    );

    // Above the maximum zoom, the given zoom level is ignored.
    assert_eq!(
        supercluster
            .with_cluster_max_zoom(8)
            .cluster_expansion_zoom(cluster_id),
        Ok(5)
    );
}

#[test]
fn test_filtered_cluster_expansion_zoom() {
    let supercluster = load_supercluster(create_options());

    // Only the points with a name that starts with a letter after N are left, so some of the
    // children of the cluster are left out, and it expands on or after the zoom level it did.
    let filter = |place: &Feature| {
        place
            .property("name")
            .and_then(|name| name.as_str())
            .is_some_and(|name| name > "N")
    };

    for (zoom, name) in CLUSTERS {
        let cluster_id = get_cluster_id(&supercluster, zoom, name);
        let expansion_zoom = supercluster.cluster_expansion_zoom(cluster_id).unwrap();
        let filtered_expansion_zoom = supercluster
            .with_filter(supercluster.filter(filter))
            .unwrap()
            .cluster_expansion_zoom(cluster_id)
            .unwrap();

        assert!(filtered_expansion_zoom >= expansion_zoom);
        assert!(filtered_expansion_zoom <= 17);
    }
}

#[test]
fn test_leaves() {
    let expected_names = vec![
        "Niagara Falls",
        "Cape San Blas",
        "Cape Sable",
        "Cape Canaveral",
        "San  Salvador",
        "Cabo Gracias a Dios",
        "I. de Cozumel",
        "Grand Cayman",
        "Miquelon",
        "Cape Bauld",
    ];

    let supercluster = load_supercluster(create_options());

    let leaf_names: Vec<String> = supercluster
        .leaves(get_cluster_id(&supercluster, 0, "Cape Cod"))
        .unwrap()
        .iter()
        .skip(5)
        .take(10)
        .map(|leaf| leaf.property("name").unwrap().as_str().unwrap().to_string())
        .collect();

    assert_eq!(leaf_names.len(), expected_names.len());
    assert_eq!(leaf_names, expected_names);
}

#[test]
fn test_leaves_of_unknown_cluster() {
    let supercluster = load_supercluster(create_options());

    assert_eq!(
        supercluster.leaves(ClusterId::new(100000)).err(),
        Some(Error::ClusterNotFound)
    );
}

#[test]
fn test_leaves_matches_point_count_and_children() {
    let supercluster = load_supercluster(create_options());

    let mut clusters = 0;

    // Every zoom level that clusters, so every cluster is checked
    for zoom in 0..=16 {
        for bbox_item in supercluster.clusters([-180.0, -90.0, 180.0, 90.0], zoom) {
            if let Item::Cluster(cluster) = bbox_item.item() {
                let leaves: Vec<&Feature> =
                    supercluster.leaves(cluster.id()).unwrap().iter().collect();

                assert_eq!(leaves.len(), cluster.total_count() as usize);

                // The leaves are the points of the children, in the order of the children
                let children_leaves: Vec<&Feature> = supercluster
                    .children(cluster.id())
                    .unwrap()
                    .flat_map(|child| match child {
                        Item::Cluster(child) => {
                            supercluster.leaves(child.id()).unwrap().iter().collect()
                        }
                        Item::Point { point, .. } => vec![point],
                    })
                    .collect();

                assert_eq!(leaves, children_leaves);

                clusters += 1;
            }
        }
    }

    assert!(clusters > 0);
}

#[test]
fn test_clusters_when_query_crosses_international_dateline() {
    let supercluster = Supercluster::load_features(
        create_options(),
        [-178.989, -178.99, -178.991, -178.992]
            .iter()
            .map(|lng| Feature {
                id: None,
                bbox: None,
                foreign_members: None,
                geometry: Some(Geometry::new_point([*lng, 0.0])),
                properties: Some(JsonObject::new()),
            })
            .collect(),
    )
    .unwrap();

    let non_crossing = supercluster.clusters([-179.0, -10.0, -177.0, 10.0], 1);
    let crossing = supercluster.clusters([179.0, -10.0, -177.0, 10.0], 1);

    assert!(!crossing.is_empty());
    assert!(!non_crossing.is_empty());
    assert_eq!(non_crossing.len(), crossing.len());
}

#[test]
fn test_does_not_crash_on_weird_bbox_values() {
    let supercluster = load_supercluster(create_options());

    assert_eq!(
        supercluster
            .clusters([129.42639, -103.720017, -445.930843, 114.518236], 1)
            .len(),
        26
    );
    assert_eq!(
        supercluster
            .clusters([112.207836, -84.578666, -463.149397, 120.169159], 1)
            .len(),
        27
    );
    assert_eq!(
        supercluster
            .clusters([129.886277, -82.33268, -445.470956, 120.39093], 1)
            .len(),
        26
    );
    assert_eq!(
        supercluster
            .clusters([458.220043, -84.239039, -117.13719, 120.206585], 1)
            .len(),
        25
    );
    assert_eq!(
        supercluster
            .clusters([456.713058, -80.354196, -118.644175, 120.539148], 1)
            .len(),
        25
    );
    assert_eq!(
        supercluster
            .clusters([453.105328, -75.857422, -122.251904, 120.73276], 1)
            .len(),
        25
    );
    assert_eq!(
        supercluster.clusters([-180.0, -90.0, 180.0, 90.0], 1).len(),
        61
    );
}

#[test]
fn test_cartesian_coordinates() {
    let data = load_cartesian();
    let range = get_data_range(&data).unwrap();

    let options = Options::builder()
        .radius(20.0)
        .extent(512)
        .min_points(2)
        .max_zoom(16)
        .coordinate_system(CoordinateSystem::Cartesian { range })
        .build()
        .unwrap();
    let supercluster = Supercluster::load_features(options, data).unwrap();

    let clusters = supercluster.clusters([0.0, 0.0, 1000.0, 1000.0], 0);
    let mut point_counts: Vec<usize> = clusters
        .iter()
        .map(|bbox_item| get_point_count(&bbox_item.item()))
        .collect();

    // The clusters of a zoom level come in no set order
    point_counts.sort_unstable();
    assert_eq!(point_counts, vec![1, 1, 3, 3]);

    for bbox_item in &clusters {
        let point_count = bbox_item.to_feature().property("point_count").cloned();

        match bbox_item.item() {
            Item::Cluster(_) => assert_eq!(point_count, Some(3.into())),
            Item::Point { .. } => assert_eq!(point_count, None),
        }
    }
}

#[test]
fn test_tile_cartesian_scales_both_axes_by_the_longer_one() {
    // 110 wide and 70 high, so both axes scale by 110, and X 45 and Y 35 are both at 0.5, the
    // middle of the tile. The two points near the middle form a cluster on zoom level 0
    let range = DataRange::new(-10.0, -20.0, 100.0, 50.0);
    let options = Options::builder()
        .coordinate_system(CoordinateSystem::Cartesian { range })
        .build()
        .unwrap();
    let points = vec![[-10.0, -20.0], [44.0, 35.0], [46.0, 35.0]];
    let supercluster = Supercluster::load(options, points, |point| Some(*point)).unwrap();

    let mut positions: Vec<(i32, i32)> = supercluster
        .tile(0, 0, 0)
        .items
        .iter()
        .map(|tile_item| (tile_item.x(), tile_item.y()))
        .collect();

    positions.sort_unstable();
    assert_eq!(positions, [(0, 0), (256, 256)]);

    // The center of the cluster is back in the units of the data
    let centers: Vec<[f64; 2]> = supercluster
        .clusters([-10.0, -20.0, 100.0, 50.0], 0)
        .iter()
        .filter_map(|bbox_item| bbox_item.center())
        .collect();

    assert_eq!(centers.len(), 1);
    assert!((centers[0][0] - 45.0).abs() < 1e-9 && (centers[0][1] - 35.0).abs() < 1e-9);
}

#[test]
fn test_tile_cartesian_axes_starting_apart() {
    // Each axis starts at its own minimum, so the corners of the range are the corners of the tile
    // of zoom level 0, though Y starts far from where X does
    let range = DataRange::new(0.0, 500.0, 100.0, 600.0);
    let options = Options::builder()
        .coordinate_system(CoordinateSystem::Cartesian { range })
        .build()
        .unwrap();
    let points = vec![[0.0, 500.0], [100.0, 600.0]];
    let supercluster = Supercluster::load(options, points, |point| Some(*point)).unwrap();

    let mut positions: Vec<(i32, i32)> = supercluster
        .tile(0, 0, 0)
        .items
        .iter()
        .map(|tile_item| (tile_item.x(), tile_item.y()))
        .collect();

    positions.sort_unstable();
    assert_eq!(positions, [(0, 0), (512, 512)]);

    // A bounding box in the units of the data finds the point in it only
    let items = supercluster.clusters([0.0, 500.0, 50.0, 550.0], 16);

    assert_eq!(items.len(), 1);
    assert!(matches!(items[0].item(), Item::Point { index: 0, .. }));
}
