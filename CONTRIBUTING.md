# Contributing to Supercluster

Thank you for your interest in contributing to the Supercluster project!

We welcome contributions from the community and appreciate your efforts to improve the project.

## How to Contribute

There are several ways you can contribute to the project:

### Reporting Bugs

If you encounter any bugs, please [submit an issue](https://github.com/chargetrip/supercluster-rs/issues) with detailed information about the problem and steps to reproduce it. Include any relevant logs or screenshots that can help us understand the issue.

### Feature Requests

If you have ideas for new features, feel free to [submit an issue](https://github.com/chargetrip/supercluster-rs/issues) with a detailed description of the feature and its potential use cases. We appreciate your input and will consider your suggestions for future releases.

### Code of Conduct

Please note that this project is released with a Contributor Code of Conduct. By participating in this project, you agree to abide by its terms.

### Submitting Pull Requests

We welcome pull requests for bug fixes, new features, and improvements. To submit a pull request, follow these steps:

1. **Fork the repository**: Click the "Fork" button at the top right corner of the repository page to create a copy of the repository in your GitHub account.

2. **Clone the repository**: Clone your forked repository to your local machine using the following command:

    ```sh
    git clone git@github.com:chargetrip/supercluster-rs.git
    ```

3. **Create a new branch**: Create a new branch for your changes using the following command:

    ```sh
    git checkout -b my-feature-branch
    ```

4. **Make your changes**: Make the necessary changes to the codebase. Ensure that your code follows the project's coding standards and includes appropriate tests.

5. **Commit your changes**: Commit your changes with a descriptive commit message using the following command:

    ```sh
    git commit -m "feat: description of my changes"
    ```

6. **Push your changes**: Push your changes to your forked repository using the following command:

    ```sh
    git push origin my-feature-branch
    ```

7. **Create a pull request**: Go to the original repository and click the `New pull request` button. Select your branch and provide a detailed description of your changes. Submit the pull request for review.

### Building the project

To build the project, run the following command:

```sh
cargo build
```

### Testing the project

To run the tests with all features, including the README examples as doc tests, use:

```sh
cargo test --all-features
```

To run the tests without any feature, use:

```sh
cargo test
```

To run the tests with a specific feature, use:

```sh
cargo test --features geojson
```

The crate must also build with every combination of features, which CI checks with:

```sh
for features in geojson serde tracing "geojson serde tracing"; do
  cargo check --locked --all-targets --no-default-features --features "$features"
done
```

To run a single unit test or integration test while you work, filter by name instead of running the
whole suite:

```sh
# A unit test, in src/**/mod tests
cargo test --lib test_tile_without_loaded_points

# An integration test, in tests/<file>.rs
cargo test --test test_supercluster test_cluster_expansion_zoom
```

### Code Quality Checks

Run [clippy](https://github.com/rust-lang/rust-clippy) to lint the code. `--all-targets` skips the benchmarks that `cargo bench` runs only by name, so the second command lints every benchmark:

```sh
cargo clippy --locked --all-targets --all-features --no-deps -- -D warnings
cargo clippy --locked --bench '*' --all-features --no-deps -- -D warnings
```

Run [rustfmt](https://github.com/rust-lang/rustfmt) to format the code:

```sh
cargo fmt
```

Check formatting without changing any files, as CI does:

```sh
cargo fmt -- --check
```

### Documentation

Generate the documentation in HTML format, including the items behind features:

```bash
cargo doc --all-features --open
```

CI also fails the build on any rustdoc warning, such as a missing doc comment:

```sh
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
```

### Coverage

CI measures test coverage with [`cargo-tarpaulin`](https://github.com/xd009642/tarpaulin). To run it
locally, install it once:

```sh
cargo install --locked cargo-tarpaulin
```

Then run the same check CI runs. It leaves the benchmarks out, because tests cannot run them:

```sh
cargo tarpaulin --tests --bins --all-targets --all-features --locked --exclude-files "benches/*"
```

Where the default engine does not run, for example on ARM Linux, add `--engine llvm`.

### Benchmarks

You can run benchmarks locally for the changes you have made to the project.
The project uses [`criterion`](https://bheisler.github.io/criterion.rs/book/index.html) as its benchmarking tool.

To run a benchmark against the changes you have made, for example, you can run;

```sh
# Run all benchmarks, which need the `geojson` feature
cargo bench --features geojson

# Run all tests in the `benches/supercluster_bench.rs` file
cargo bench --features geojson --bench supercluster_bench

# Run only the benchmarks with a million points, which are slow
cargo bench --features geojson --bench supercluster_bench -- "one million points"

# Compare with version 3.0.8, which `cargo bench` runs only when `--bench` names it, because it is slow
cargo bench --features geojson --bench v3_comparison_bench

# After running benches, you can check the statistics under `target/criterion`

# Print the table of "What a request costs" in the README, on every zoom level, to the terminal.
# It does not use criterion, so it writes nothing under `target/criterion`
cargo bench --bench request_cost_bench
```

They measure:

- **Getting a tile:** retrieving a tile from a supercluster.
- **Getting clusters:** retrieving clusters for a given bounding box and zoom level.
- **Loading points:** loading points into a supercluster.
- **Filtering tiles:** filtering a tile with a `Filter`, with a `CachedFilter` that `Filter::cache` made, and with a combined filter of cached filters.
- **One million points:** loading a million points, and getting and filtering tiles from them.
- **Comparison with version 3:** loading and the queries of version 3.0.8, on the same points. It runs only when `--bench` names it.
- **What a request costs:** the table of [What a request costs](https://github.com/chargetrip/supercluster-rs#what-a-request-costs) in the README, on every zoom level. It runs only when `--bench` names it.

See the [`benches` directory](https://github.com/chargetrip/supercluster-rs/tree/main/benches) for the details of each scenario.

## Examples

We encourage contributors to create examples that demonstrate the features of the `supercluster` crate. Examples help users understand how to use the crate and provide practical use cases.

### Creating an Example

1. **Create a new example file**: Add a new file in the examples directory with a descriptive name, such as `examples/my_feature_example.rs`.

2. **Write the example code**: Write the code that demonstrates the feature. Ensure that the code is well-documented and includes comments explaining each step.

3. **Test the example**: Run the example to ensure it works as expected using the following command:

    ```sh
    cargo run --example my_feature_example
    ```

4. **Submit a pull request**: Follow the steps in the `Submitting Pull Requests` section to submit your example.

### Running Examples

To run an example, use the following command:

```sh
cargo run --example example_name
```

Replace `example_name` with the name of the example file (without the `.rs` extension). If the example needs a feature, add `--features`, such as `cargo run --example serialized --features serde`.

## Getting Help

If you need help or have any questions, feel free to submit an issue or reach out to the maintainers.

Thank you for contributing to Supercluster!
