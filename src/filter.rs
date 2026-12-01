//! # Filter module
//!
//! Contains the filters that `with_filter` takes: a `Filter`, which runs a closure on the
//! points of each query, a `CachedFilter`, which `cache` finds once so many queries can reuse it,
//! and their combined filters, with the bit sets the filtered queries share.

use crate::{
    sums::{sub, sum_bits, Positions, Sums},
    Supercluster,
};

use std::{
    borrow::Borrow,
    fmt::{self, Debug, Formatter},
    iter, mem,
    ops::Range,
    ptr,
    sync::{Arc, Weak},
};

/// The points of a supercluster that pass a closure, found once by `Filter::cache` so that many
/// queries can reuse them. It is a snapshot and does not follow the data the closure
/// read, so make a new one when that data changes.
///
/// It holds one bit per point, and a count and a sum of the positions for every 64 points. A query
/// counts the points of a cluster that pass, and finds their center, with a few lookups, however
/// large the cluster is. A million points take about 445 KB. The `and` and `or` methods and the
/// `not` function combine cached filters into a `CombinedFilter`.
///
/// A cached filter works with the supercluster that made it and with its clones, which hold the
/// same points in the same order. `with_filter` on any other supercluster returns
/// `Error::ForeignCachedFilter`, even if it was loaded from the same points. See `Filter::cache`
/// for an example.
#[derive(Clone)]
pub struct CachedFilter {
    /// One bit per point, in the order of `Supercluster::points`, set when the point passes.
    words: Vec<u64>,

    /// The number of points, whose bits the words hold.
    points: usize,

    /// The number of bits set before every word, followed by the number in all of them.
    ranks: Vec<u32>,

    /// The running sums of the positions of the points that pass, with the positions of the
    /// supercluster that made it. A cached filter without positions belongs to no supercluster, so
    /// no query reads them, and it has an empty table.
    sums: Sums,

    /// The positions of the points of the supercluster that made it, which `cache` sums, and
    /// which tell a query whether the cached filter belongs to its supercluster. The reference is weak,
    /// so a cached filter does not keep the positions after the supercluster is dropped.
    positions: Weak<Positions>,
}

impl CachedFilter {
    /// Create a cached filter from one bit per point of `points` points, set when the point
    /// passes, and the positions of the points of its supercluster, or `None` when it was dropped.
    /// The bits past the last point are cleared.
    pub(crate) fn new(
        mut words: Vec<u64>,
        points: usize,
        positions: Option<&Arc<Positions>>,
    ) -> Self {
        debug_assert_eq!(words.len(), points.div_ceil(64));

        if let (Some(last), 1..) = (words.last_mut(), points % 64) {
            *last &= (1 << (points % 64)) - 1;
        }

        let mut ranks = Vec::with_capacity(words.len() + 1);
        let mut rank = 0;

        ranks.push(rank);

        for word in &words {
            rank += word.count_ones();
            ranks.push(rank);
        }

        let sums = match positions {
            Some(positions) => Sums::new(
                words.len(),
                |index| words[index],
                |leaf| positions.quantized(leaf),
            ),
            None => Sums::new(0, |_| 0, |_| [0, 0]),
        };

        CachedFilter {
            words,
            points,
            ranks,
            sums,
            positions: positions.map_or_else(Weak::new, Arc::downgrade),
        }
    }

    /// Check whether the cached filter belongs to the supercluster with the positions `positions`.
    /// The weak reference keeps the place of the positions it points to, so the positions of a new
    /// supercluster never take it, and a cached filter without positions belongs to none.
    fn belongs_to(&self, positions: &Positions) -> bool {
        ptr::eq(self.positions.as_ptr(), positions)
    }

    /// Find the first point at the positions of `range` that passes, or that fails when `pass` is
    /// `false`, with a binary search over the counts, so a long run of other points costs about as
    /// little as a short one.
    fn first(&self, range: Range<usize>, pass: bool) -> Option<usize> {
        // The points before `position` that pass, or that fail, from the number that pass
        let counted = |position: usize, passing: u32| {
            if pass {
                passing
            } else {
                position as u32 - passing
            }
        };
        let before = counted(range.start, self.rank(range.start));

        if counted(range.end, self.rank(range.end)) == before {
            return None;
        }

        // The first word with more points counted up to its end than before the range holds it.
        // The bits past the last point count as failing, but the point of the range comes first
        let start = range.start / 64;
        let end = range.end.div_ceil(64).min(self.words.len());
        let (mut word, mut last) = (start, end - 1);

        while word < last {
            let middle = (word + last) / 2;

            if counted((middle + 1) * 64, self.ranks[middle + 1]) > before {
                last = middle;
            } else {
                word = middle + 1;
            }
        }

        let mut bits = if pass {
            self.words[word]
        } else {
            !self.words[word]
        };

        if word == start {
            bits &= !0u64 << (range.start % 64);
        }

        Some(word * 64 + bits.trailing_zeros() as usize)
    }

    /// Combine the points that pass both this cached filter and `other`: a cached filter, behind a
    /// reference, an `Arc` or a `Box`, or a combined filter, by value or by reference.
    ///
    /// Combining runs nothing: the combined filter borrows the cached filters, and a query
    /// evaluates it on the points it reads only, so its cost grows with the points of the query,
    /// not with all the points. Both cached filters must come from the supercluster that
    /// `with_filter` is called on, or it returns `Error::ForeignCachedFilter`.
    ///
    /// # Examples
    ///
    /// ```
    /// use supercluster::{Supercluster, Options};
    ///
    /// // A station is a longitude, a latitude, its power in kW and whether it is available
    /// let stations = vec![(10.0, 50.0, 150, true), (10.001, 50.0, 150, false), (10.002, 50.0, 11, true)];
    /// let supercluster = Supercluster::load(Options::default(), stations, |station| {
    ///     Some([station.0, station.1])
    /// })?;
    ///
    /// // Cache once per attribute, then combine them for each request
    /// let fast = supercluster.filter(|station| station.2 >= 50).cache();
    /// let available = supercluster.filter(|station| station.3).cache();
    ///
    /// // The items borrow the cached filters, not the combined filter, so it can be a temporary
    /// let items = supercluster.with_filter(fast.and(&available))?.tile(0, 0, 0).items;
    ///
    /// assert_eq!(items[0].count(), 1);
    /// # Ok::<(), supercluster::Error>(())
    /// ```
    #[must_use]
    pub fn and<'s>(&'s self, other: impl Into<CombinedFilter<'s>>) -> CombinedFilter<'s> {
        CombinedFilter::from(self).and(other)
    }

    /// Combine the points that pass this cached filter, `other` or both, like `and`.
    #[must_use]
    pub fn or<'s>(&'s self, other: impl Into<CombinedFilter<'s>>) -> CombinedFilter<'s> {
        CombinedFilter::from(self).or(other)
    }

    /// Get the number of clustered points that pass, which it counts once, when it is made. The
    /// points that were left out of the clustering never count.
    ///
    /// # Examples
    ///
    /// ```
    /// use supercluster::{Supercluster, Options};
    ///
    /// // A point is a longitude, a latitude and whether it is available
    /// let points = vec![(10.0, 50.0, true), (10.001, 50.0, false), (10.002, 50.0, true)];
    /// let supercluster = Supercluster::load(Options::default(), points, |point| {
    ///     Some([point.0, point.1])
    /// })?;
    ///
    /// assert_eq!(supercluster.filter(|point| point.2).cache().count(), 2);
    /// # Ok::<(), supercluster::Error>(())
    /// ```
    #[must_use]
    pub fn count(&self) -> u32 {
        self.ranks[self.words.len()]
    }

    /// Count the points at the positions of `range` that pass, or that fail when `pass` is `false`,
    /// and find which ones, or get `None` if there are none.
    fn matches(&self, range: Range<usize>, pass: bool) -> Option<(u32, Matches<'_>)> {
        let passing = self.count_in(range.clone());

        if pass {
            Matches::found(passing, range.len(), || Matches::Shared(self))
        } else {
            let failing = range.len() as u32 - passing;

            Matches::found(failing, range.len(), || Matches::Inverted(self))
        }
    }

    /// Check whether a point at the positions of `range` passes, or fails when `pass` is `false`.
    fn any(&self, range: Range<usize>, pass: bool) -> bool {
        let passing = self.count_in(range.clone()) as usize;

        if pass {
            passing > 0
        } else {
            passing < range.len()
        }
    }

    /// Count the points at the positions of `range` that pass.
    pub(crate) fn count_in(&self, range: Range<usize>) -> u32 {
        self.rank(range.end) - self.rank(range.start)
    }

    /// Count the points before `position` that pass.
    fn rank(&self, position: usize) -> u32 {
        let word = position / 64;

        match self.words.get(word) {
            Some(bits) => self.ranks[word] + (bits & ((1 << (position % 64)) - 1)).count_ones(),
            None => self.ranks[self.words.len()],
        }
    }
}

// Written by hand, because a derive would print every bit.
impl Debug for CachedFilter {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CachedFilter")
            .field("passing", &self.count())
            .finish_non_exhaustive()
    }
}

/// A filter that combines cached filters with the `and` and `or` methods and the `not` function,
/// which each query works out again, on the points it reads only. It borrows the cached filters
/// and runs nothing when it is made.
///
/// Its cost grows with the points of the query, not with all the points. Nothing is cached, so it
/// always reads the current cached filters. `cache` turns it into a `CachedFilter`, which a query
/// reads in constant time, to keep a combined filter that many queries share. It combines cached
/// filters only, because a `Filter` runs its closure on each query instead.
///
/// Its own `and` and `or` take it by value, so one expression combines any number of cached
/// filters, such as `a.or(&b).and(not(&c))`. To use a combined filter in another one and keep it,
/// pass a reference to it, which copies its steps.
#[derive(Clone)]
pub struct CombinedFilter<'s> {
    /// The steps that evaluate the combined filter, in postfix order.
    steps: Vec<Step<'s>>,
}

/// One step of the evaluation of a combined filter.
#[derive(Clone, Copy)]
enum Step<'s> {
    /// Take the bits of a cached filter.
    Take(&'s CachedFilter),

    /// Invert the bits of the last one.
    Not,

    /// Combine the last two into one.
    Combine(Operation),
}

/// How a step combines the last two bit sets into one.
#[derive(Clone, Copy)]
enum Operation {
    /// Keep the bits that both have.
    And,

    /// Keep the bits that either has.
    Or,

    /// Keep the bits of the first, and the ones the second does not have, which `or` of a `not`
    /// becomes, like `AndNot`.
    OrNot,

    /// Keep the bits of the first that the second does not have, which `and` of a `not` becomes,
    /// so it reads the bits once instead of inverting them first.
    AndNot,
}

// A cached filter behind a reference, an `Arc`, a `Box` or an `Rc`
impl<'s, T: Borrow<CachedFilter> + ?Sized> From<&'s T> for CombinedFilter<'s> {
    fn from(cached: &'s T) -> Self {
        CombinedFilter {
            steps: vec![Step::Take(T::borrow(cached))],
        }
    }
}

// A combined filter that is reused, which copies its steps
impl<'s> From<&CombinedFilter<'s>> for CombinedFilter<'s> {
    fn from(combined: &CombinedFilter<'s>) -> Self {
        combined.clone()
    }
}

impl<'s> CombinedFilter<'s> {
    /// Combine the points that pass both this combined filter and `other`, like
    /// `CachedFilter::and`.
    #[must_use]
    pub fn and(self, other: impl Into<CombinedFilter<'s>>) -> CombinedFilter<'s> {
        self.combine(other.into(), Operation::And, Operation::AndNot)
    }

    /// Combine the points that pass this combined filter, `other` or both, like `CachedFilter::or`.
    #[must_use]
    pub fn or(self, other: impl Into<CombinedFilter<'s>>) -> CombinedFilter<'s> {
        self.combine(other.into(), Operation::Or, Operation::OrNot)
    }

    /// Evaluate the combined filter on every point into a `CachedFilter`, which a query reads in
    /// constant time, and which does not borrow the cached filters it combines, so a cache can keep
    /// it. It reads the positions of the points that pass, so a query finds the center of the
    /// points of a cluster that pass without reading them again. When the cached filters come from
    /// different superclusters, or their supercluster was dropped, `with_filter` rejects the result
    /// with `Error::ForeignCachedFilter`.
    ///
    /// # Examples
    ///
    /// ```
    /// use supercluster::{CachedFilter, Supercluster, Options};
    ///
    /// // A station is a longitude, a latitude, its power in kW and whether it is available
    /// let stations = vec![(10.0, 50.0, 150, true), (10.001, 50.0, 150, false), (10.002, 50.0, 11, true)];
    /// let supercluster = Supercluster::load(Options::default(), stations, |station| {
    ///     Some([station.0, station.1])
    /// })?;
    /// let fast = supercluster.filter(|station| station.2 >= 50).cache();
    /// let available = supercluster.filter(|station| station.3).cache();
    ///
    /// // A cache can keep it, because it does not borrow `fast` and `available`
    /// let cached: CachedFilter = fast.and(&available).cache();
    ///
    /// assert_eq!(supercluster.with_filter(&cached)?.tile(0, 0, 0).items[0].count(), 1);
    /// # Ok::<(), supercluster::Error>(())
    /// ```
    #[must_use]
    pub fn cache(&self) -> CachedFilter {
        let points = self
            .cached_filters()
            .map(|cached| cached.points)
            .max()
            .unwrap_or_default();
        let mut scratch = Scratch::default();

        // `not` sets the bits past the last point, which `CachedFilter::new` clears
        let words = mem::take(evaluate(&self.steps, 0..points.div_ceil(64), &mut scratch));

        // The sums are built now from the positions of the supercluster of the cached filters. When
        // the cached filters come from different superclusters, or theirs was dropped, the result
        // has no positions, so it belongs to no supercluster and `with_filter` rejects it
        let mut cached = self.cached_filters();
        let positions = cached
            .next()
            .filter(|first| cached.all(|other| other.positions.ptr_eq(&first.positions)))
            .and_then(|first| first.positions.upgrade());

        CachedFilter::new(words, points, positions.as_ref())
    }

    /// Iterate over the cached filters the combined filter combines.
    fn cached_filters(&self) -> impl Iterator<Item = &'s CachedFilter> + '_ {
        self.steps.iter().filter_map(|step| match step {
            Step::Take(cached) => Some(*cached),
            _ => None,
        })
    }

    /// Combine this combined filter with `other` in one more step, with `operation`, or with
    /// `negated` when `other` is a `not`, which reads the bits of `other` once instead of inverting
    /// them first.
    fn combine(
        mut self,
        mut other: CombinedFilter<'s>,
        operation: Operation,
        negated: Operation,
    ) -> CombinedFilter<'s> {
        // The last step is the root of `other`
        let operation = match other.steps.last() {
            Some(Step::Not) => {
                other.steps.pop();
                negated
            }
            _ => operation,
        };

        self.steps.extend(other.steps);
        self.steps.push(Step::Combine(operation));

        self
    }
}

/// Keep the points that do not pass `filter`: a cached filter, behind a reference, an `Arc` or a
/// `Box`, or a combined filter, by value or by reference. Like `and` and `or`, it runs nothing, and
/// a query evaluates it on the points it reads only. The negation of a single cached filter
/// reads the counts of that cached filter, so it is nearly as fast as caching the negation,
/// without a cached copy of its own.
///
/// # Examples
///
/// ```
/// use supercluster::{not, Supercluster, Options};
///
/// // A station is a longitude, a latitude, its power in kW and whether it is available
/// let stations = vec![(10.0, 50.0, 150, true), (10.001, 50.0, 150, false), (10.002, 50.0, 11, true)];
/// let supercluster = Supercluster::load(Options::default(), stations, |station| {
///     Some([station.0, station.1])
/// })?;
/// let fast = supercluster.filter(|station| station.2 >= 50).cache();
/// let available = supercluster.filter(|station| station.3).cache();
///
/// // The stations that are slow or not available
/// let items = supercluster.with_filter(not(&fast).or(not(&available)))?.tile(0, 0, 0).items;
///
/// assert_eq!(items[0].count(), 2);
/// # Ok::<(), supercluster::Error>(())
/// ```
#[must_use]
pub fn not<'s>(filter: impl Into<CombinedFilter<'s>>) -> CombinedFilter<'s> {
    let mut filter = filter.into();

    // The last step is the root of the filter, so a negated filter loses its `not` instead
    if let Some(Step::Not) = filter.steps.last() {
        filter.steps.pop();
    } else {
        filter.steps.push(Step::Not);
    }

    filter
}

// Written by hand, because a derive would print the cached filters it combines.
impl Debug for CombinedFilter<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let cached_filters = self.cached_filters().count();

        formatter
            .debug_struct("CombinedFilter")
            .field("cached_filters", &cached_filters)
            .finish_non_exhaustive()
    }
}

/// A filter that runs a closure on the points of each query that gets it, which
/// `Supercluster::filter` makes.
///
/// It runs nothing when it is made and caches nothing, so every query reads the current data. A
/// query runs the closure only on the points it covers: those in or near its tile or bounding box,
/// or those of the cluster `cluster_expansion_zoom` gets. A query that covers the most points
/// costs the most. `cache` runs the closure once on every point instead, for many queries to
/// reuse.
///
/// It borrows the supercluster that made it, whose points `cache` reads, so it cannot outlive that
/// supercluster, and it is `Send` only when the points are `Sync`. A query runs the closure on its
/// own points, so it works with every supercluster of the same type of points. To keep a condition
/// across superclusters, keep the closure and make a filter per request. See
/// `Supercluster::filter` for an example.
pub struct Filter<'a, P, F> {
    /// The supercluster that made the filter.
    supercluster: &'a Supercluster<P>,

    /// The closure, which returns `true` for a point that passes.
    filter: F,
}

impl<'a, P, F> Filter<'a, P, F> {
    /// Create a filter that runs `filter` on the points of each query, made by `supercluster`.
    pub(crate) fn new(supercluster: &'a Supercluster<P>, filter: F) -> Self {
        Filter {
            supercluster,
            filter,
        }
    }
}

impl<P, F: Fn(&P) -> bool> Filter<'_, P, F> {
    /// Run the closure once on every point that was clustered, and cache which ones pass, for the
    /// queries of `with_filter` to reuse. The points do not change after `load`, so cache it again
    /// only when the closure reads data that changes, outside the points or shared through them.
    ///
    /// The scan does not branch on what the closure returns, so it runs as fast as the closure
    /// allows. It then sums the positions of the points that pass, so a query finds the center of
    /// the points left in a cluster without reading them.
    ///
    /// The closure is `Fn`, so a closure that keeps state, such as a count, holds it in a `Cell` or
    /// an atomic.
    ///
    /// # Examples
    ///
    /// ```
    /// use supercluster::{Supercluster, Options};
    ///
    /// // A point is a longitude, a latitude and whether it is available
    /// let points = vec![(10.0, 50.0, true), (10.001, 50.0, false), (10.002, 50.0, true)];
    /// let supercluster = Supercluster::load(Options::default(), points, |point| {
    ///     Some([point.0, point.1])
    /// })?;
    ///
    /// // Run the filter once, then reuse it for every tile until the availability changes
    /// let available = supercluster.filter(|point| point.2).cache();
    /// let items = supercluster.with_filter(&available)?.tile(0, 0, 0).items;
    ///
    /// // The cluster holds the two available points and moves to their center
    /// assert_eq!(items[0].count(), 2);
    ///
    /// assert!(matches!(
    ///     items[0].center(),
    ///     Some([lng, lat]) if (lng - 10.001).abs() < 1e-9 && (lat - 50.0).abs() < 1e-9
    /// ));
    /// # Ok::<(), supercluster::Error>(())
    /// ```
    #[must_use]
    pub fn cache(&self) -> CachedFilter {
        let supercluster = self.supercluster;
        let points = &supercluster.points()[..supercluster.clustered_points()];

        CachedFilter::new(
            filter_bits(points, &self.filter).collect(),
            points.len(),
            Some(supercluster.positions()),
        )
    }
}

// Written by hand, because a derive would also require the point type to be `Clone`, and a filter
// only holds a reference to the supercluster.
impl<P, F: Clone> Clone for Filter<'_, P, F> {
    fn clone(&self) -> Self {
        Filter {
            supercluster: self.supercluster,
            filter: self.filter.clone(),
        }
    }
}

// Written by hand, because a closure has nothing to print, and the supercluster prints every point.
impl<P, F> Debug for Filter<'_, P, F> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Filter").finish_non_exhaustive()
    }
}

/// What `with_filter` keeps the points of: a `Filter`, by value or by reference, a `CachedFilter`,
/// behind a reference, an `Arc` or a `Box`, or a `CombinedFilter`, by value or by reference. `'s`
/// is the lifetime of the cached filters, which the items of a query borrow, and `P` is the type of
/// the points. Only this crate implements it.
pub trait AsFilter<'s, P>: private::Sealed<'s, P> {}

impl<'s, P, F: Fn(&P) -> bool> AsFilter<'s, P> for Filter<'_, P, F> {}

impl<'s, P, F: Fn(&P) -> bool> AsFilter<'s, P> for &Filter<'_, P, F> {}

impl<'s, P, T: Borrow<CachedFilter> + ?Sized> AsFilter<'s, P> for &'s T {}

impl<'s, P> AsFilter<'s, P> for CombinedFilter<'s> {}

impl<'s, P> AsFilter<'s, P> for &CombinedFilter<'s> {}

/// The trait that keeps other crates from implementing `AsFilter`, with what the queries need.
pub(crate) mod private {
    use std::ops::Range;

    use super::{Matches, Positions, Scratch};

    /// What a query needs from the filter it gets, whose cached filters live for `'s`, on points of
    /// the type `P`.
    pub trait Sealed<'s, P> {
        /// Count the points at the positions of `range` in `points`, the points of the
        /// supercluster of the query, that pass, and find which ones, or get `None` if no point
        /// passes. `scratch` holds buffers that a query reuses for every item.
        fn matches(
            &self,
            points: &[P],
            range: Range<usize>,
            scratch: &mut Scratch,
        ) -> Option<(u32, Matches<'s>)>;

        /// Check whether a point at the positions of `range` in `points` passes. `scratch` holds
        /// buffers that a query reuses for every check.
        fn any(&self, points: &[P], range: Range<usize>, scratch: &mut Scratch) -> bool;

        /// Check whether the filter belongs to the supercluster with the positions `positions`,
        /// which a query checks before it reads them.
        fn belongs_to(&self, positions: &Positions) -> bool;
    }
}

impl<'s, P, F: Fn(&P) -> bool> private::Sealed<'s, P> for Filter<'_, P, F> {
    fn matches(
        &self,
        points: &[P],
        range: Range<usize>,
        scratch: &mut Scratch,
    ) -> Option<(u32, Matches<'s>)> {
        let first = range.start;

        // One buffer for the bits of every cluster, which an item takes only when some of its
        // points fail, so a cluster whose points all pass allocates nothing
        match &points[range] {
            // A point needs no bits
            [point] => (self.filter)(point).then_some((1, Matches::All)),
            points => {
                let bits = scratch.result();

                bits.clear();
                bits.extend(filter_bits(points, &self.filter));

                let count = bits.iter().map(|word| word.count_ones()).sum();

                Matches::found(count, points.len(), || Matches::Local {
                    words: mem::take(bits),
                    first,
                })
            }
        }
    }

    fn any(&self, points: &[P], range: Range<usize>, _: &mut Scratch) -> bool {
        points[range].iter().any(&self.filter)
    }

    // The closure runs on the points of the query, so it fits every supercluster
    fn belongs_to(&self, _: &Positions) -> bool {
        true
    }
}

impl<'s, P, F: Fn(&P) -> bool> private::Sealed<'s, P> for &Filter<'_, P, F> {
    fn matches(
        &self,
        points: &[P],
        range: Range<usize>,
        scratch: &mut Scratch,
    ) -> Option<(u32, Matches<'s>)> {
        (**self).matches(points, range, scratch)
    }

    fn any(&self, points: &[P], range: Range<usize>, scratch: &mut Scratch) -> bool {
        (**self).any(points, range, scratch)
    }

    fn belongs_to(&self, positions: &Positions) -> bool {
        (**self).belongs_to(positions)
    }
}

impl<'s, P, T: Borrow<CachedFilter> + ?Sized> private::Sealed<'s, P> for &'s T {
    fn matches(&self, _: &[P], range: Range<usize>, _: &mut Scratch) -> Option<(u32, Matches<'s>)> {
        T::borrow(*self).matches(range, true)
    }

    fn any(&self, _: &[P], range: Range<usize>, _: &mut Scratch) -> bool {
        T::borrow(self).any(range, true)
    }

    fn belongs_to(&self, positions: &Positions) -> bool {
        T::borrow(self).belongs_to(positions)
    }
}

impl<'s, P> private::Sealed<'s, P> for CombinedFilter<'s> {
    fn matches(
        &self,
        _: &[P],
        range: Range<usize>,
        scratch: &mut Scratch,
    ) -> Option<(u32, Matches<'s>)> {
        // A single cached filter, or its negation, reads the counts of the cached filter
        match self.steps[..] {
            [Step::Take(cached)] => return cached.matches(range, true),
            [Step::Take(cached), Step::Not] => return cached.matches(range, false),
            _ => {}
        }

        let length = range.len();
        let (count, first) = evaluate_range(&self.steps, range, scratch);

        // Only an item with some points that fail takes the words, so the buffer serves the next
        // items otherwise
        Matches::found(count, length, || Matches::Local {
            words: mem::take(&mut scratch.stack[0]),
            first,
        })
    }

    fn any(&self, _: &[P], range: Range<usize>, scratch: &mut Scratch) -> bool {
        match self.steps[..] {
            [Step::Take(cached)] => return cached.any(range, true),
            [Step::Take(cached), Step::Not] => return cached.any(range, false),
            _ => {}
        }

        evaluate_range(&self.steps, range, scratch).0 > 0
    }

    fn belongs_to(&self, positions: &Positions) -> bool {
        self.cached_filters()
            .all(|cached| cached.belongs_to(positions))
    }
}

impl<'s, P> private::Sealed<'s, P> for &CombinedFilter<'s> {
    fn matches(
        &self,
        points: &[P],
        range: Range<usize>,
        scratch: &mut Scratch,
    ) -> Option<(u32, Matches<'s>)> {
        <CombinedFilter<'s> as private::Sealed<'s, P>>::matches(self, points, range, scratch)
    }

    fn any(&self, points: &[P], range: Range<usize>, scratch: &mut Scratch) -> bool {
        <CombinedFilter<'s> as private::Sealed<'s, P>>::any(self, points, range, scratch)
    }

    fn belongs_to(&self, positions: &Positions) -> bool {
        <CombinedFilter<'s> as private::Sealed<'s, P>>::belongs_to(self, positions)
    }
}

/// Buffers to evaluate combined filters, which a query reuses for every item it evaluates.
#[derive(Default)]
pub struct Scratch {
    /// The words of every step that waits for the next one, the last one on top.
    stack: Vec<Vec<u64>>,
}

impl Scratch {
    /// Get the first buffer, which holds the words of a result.
    pub(crate) fn result(&mut self) -> &mut Vec<u64> {
        if self.stack.is_empty() {
            self.stack.push(vec![]);
        }

        &mut self.stack[0]
    }

    /// Take back the words of matches that an item does not keep, so the next item reuses them.
    pub(crate) fn give_back(&mut self, matches: Matches<'_>) {
        if let Matches::Local { words, .. } = matches {
            *self.result() = words;
        }
    }
}

/// Evaluate a combined filter on the words that hold the positions of `range`, from the word of its
/// first position, into the first buffer of `scratch`. Returns the number of points of `range`
/// that pass, and the position of the first bit of the words.
fn evaluate_range(steps: &[Step<'_>], range: Range<usize>, scratch: &mut Scratch) -> (u32, usize) {
    let words = range.start / 64..range.end.div_ceil(64);
    let first = words.start * 64;
    let count = count_set(evaluate(steps, words, scratch), first, range);

    (count, first)
}

/// Evaluate a combined filter on the words of `words`, and get the result, which is the first
/// buffer of `scratch`. A word that a cached filter lacks counts as no bit set, so computing a
/// combined filter of cached filters of different superclusters does not make it panic. Every step
/// works on a whole buffer of words, which the processor runs fast.
fn evaluate<'b>(
    steps: &[Step<'_>],
    words: Range<usize>,
    scratch: &'b mut Scratch,
) -> &'b mut Vec<u64> {
    // The number of buffers on the stack that hold words of a step
    let mut top = 0;
    let mut steps = steps.iter().peekable();

    while let Some(&step) = steps.next() {
        let cached = match step {
            Step::Take(cached) => cached,
            Step::Not => {
                scratch.stack[top - 1]
                    .iter_mut()
                    .for_each(|word| *word = !*word);

                continue;
            }
            Step::Combine(operation) => {
                // An operation after two buffers combines the top one into the one below it
                top -= 1;

                let (lower, upper) = scratch.stack.split_at_mut(top);

                apply(operation, &mut lower[top - 1], &upper[0]);

                continue;
            }
        };

        let source = words_of(cached, &words);

        // An operation right after a cached filter combines its words straight into the buffer
        // below, without copying them into a buffer of their own first
        if let Some(&Step::Combine(operation)) =
            steps.next_if(|step| top > 0 && matches!(step, Step::Combine(_)))
        {
            apply(operation, &mut scratch.stack[top - 1], source);

            continue;
        }

        if scratch.stack.len() == top {
            scratch.stack.push(vec![]);
        }

        let buffer = &mut scratch.stack[top];

        buffer.clear();
        buffer.extend_from_slice(source);
        buffer.resize(words.len(), 0);
        top += 1;
    }

    &mut scratch.stack[0]
}

/// Get the words of a cached filter at the positions `words`, which are fewer when the cached
/// filter ends before them.
fn words_of<'s>(cached: &'s CachedFilter, words: &Range<usize>) -> &'s [u64] {
    let end = words.end.min(cached.words.len());
    let start = words.start.min(end);

    &cached.words[start..end]
}

/// Combine the words of `right` into `left` with an operation, one loop per operation, which the
/// compiler turns into operations on many words at once. A word that `right` lacks counts as no
/// bit set, so every bit of it is set once inverted.
fn apply(operation: Operation, left: &mut [u64], right: &[u64]) {
    let pairs = left.iter_mut().zip(right);

    match operation {
        Operation::And => {
            pairs.for_each(|(left, right)| *left &= right);

            let lacking = right.len().min(left.len());

            left[lacking..].fill(0);
        }
        Operation::Or => pairs.for_each(|(left, right)| *left |= right),
        Operation::OrNot => {
            pairs.for_each(|(left, right)| *left |= !right);

            let lacking = right.len().min(left.len());

            left[lacking..].fill(u64::MAX);
        }
        Operation::AndNot => pairs.for_each(|(left, right)| *left &= !right),
    }
}

/// Count the bits set at the positions of `range` in `words`, whose first bit is the one of
/// position `first`, which is not after the start of the range.
fn count_set(words: &[u64], first: usize, range: Range<usize>) -> u32 {
    if range.is_empty() {
        return 0;
    }

    // Unlike `range_words`, it checks the range once, at the first and the last word, not at every
    // word, and counts the words between as they are. A combined filter counts the points of every
    // item it evaluates, and the check per word made that measurably slower
    let start = range.start - first;
    let end = range.end - first;
    let (first_word, last_word) = (start / 64, (end - 1) / 64);
    let low = u64::MAX << (start % 64);
    let high = u64::MAX >> (63 - (end - 1) % 64);

    if first_word == last_word {
        return (words[first_word] & low & high).count_ones();
    }

    let middle: u32 = words[first_word + 1..last_word]
        .iter()
        .map(|word| word.count_ones())
        .sum();

    (words[first_word] & low).count_ones() + middle + (words[last_word] & high).count_ones()
}

/// Get the words that hold the positions of `range` in `words`, whose first bit is the one of
/// position `first`, each with the position of its first bit. The bits are inverted with `invert`,
/// then the ones outside the range are cleared. A word past the end of `words` has no bit set.
pub(crate) fn range_words(
    words: &[u64],
    first: usize,
    range: Range<usize>,
    invert: bool,
) -> impl Iterator<Item = (usize, u64)> + '_ {
    let (start, end) = (range.start - first, range.end - first);

    (start / 64..end.div_ceil(64)).map(move |index| {
        let low = index * 64;
        let mut bits = words.get(index).copied().unwrap_or_default();

        if invert {
            bits = !bits;
        }

        if start > low {
            bits &= !0u64 << (start - low);
        }

        if end < low + 64 {
            bits &= (1u64 << (end - low)) - 1;
        }

        (first + low, bits)
    })
}

/// Which points of a filtered item pass the filter.
#[derive(Clone)]
pub enum Matches<'a> {
    /// Every point of the item passes.
    All,

    /// Bits for some positions, set when the point there passes.
    Local {
        /// The bits.
        words: Vec<u64>,

        /// The position of the first bit of the words.
        first: usize,
    },

    /// The points of a cached filter pass.
    Shared(&'a CachedFilter),

    /// The points that fail a cached filter pass.
    Inverted(&'a CachedFilter),
}

impl<'a> Matches<'a> {
    /// Turn the number of points that pass, out of `length`, into what a query keeps: `None` when
    /// no point passes, `All` when every point passes, and what `some` returns otherwise.
    pub(crate) fn found(
        count: u32,
        length: usize,
        some: impl FnOnce() -> Matches<'a>,
    ) -> Option<(u32, Matches<'a>)> {
        match count {
            0 => None,
            _ if count as usize == length => Some((count, Matches::All)),
            _ => Some((count, some())),
        }
    }

    /// Find the position of the first point at the positions of `range` that passes.
    pub(crate) fn first(&self, range: Range<usize>) -> Option<usize> {
        match self {
            Matches::All => (!range.is_empty()).then_some(range.start),
            Matches::Local { words, first } => range_words(words, *first, range, false)
                .find(|&(_, bits)| bits != 0)
                .map(|(low, bits)| low + bits.trailing_zeros() as usize),
            Matches::Shared(cached) => cached.first(range, true),
            Matches::Inverted(cached) => cached.first(range, false),
        }
    }

    /// Iterate over the positions in `range` of the points that pass, a word at a time, so a long
    /// run of points that fail costs one step per 64 of them.
    pub(crate) fn passing(&self, range: Range<usize>) -> impl Iterator<Item = usize> + '_ {
        // Every point passes: the inverted bits of no words are all set
        let (words, first, invert) = match self {
            Matches::All => (&[][..], range.start, true),
            Matches::Local { words, first } => (&words[..], *first, false),
            Matches::Shared(cached) => (&cached.words[..], 0, false),
            Matches::Inverted(cached) => (&cached.words[..], 0, true),
        };

        range_words(words, first, range, invert).flat_map(|(low, mut bits)| {
            iter::from_fn(move || {
                let bit = bits.trailing_zeros() as usize;

                bits &= bits.wrapping_sub(1);
                (bit < 64).then_some(low + bit)
            })
        })
    }

    /// Sum the integer positions of the `count` points at the positions of `range` that pass, with
    /// the positions of the supercluster of the query.
    pub(crate) fn sum(&self, range: Range<usize>, count: u32, positions: &Positions) -> [u128; 2] {
        match self {
            Matches::All => positions.sum_all(range),
            // A query only gets a cached filter of its own supercluster, whose sums are of these
            // positions
            Matches::Shared(cached) => cached.sums.sum(
                range,
                |index| cached.words[index],
                |leaf| positions.quantized(leaf),
            ),
            // The points that fail are all the points but the ones that pass
            Matches::Inverted(cached) => sub(
                positions.sum_all(range.clone()),
                cached.sums.sum(
                    range,
                    |index| cached.words[index],
                    |leaf| positions.quantized(leaf),
                ),
            ),
            Matches::Local { words, first } => sum_passing(words, *first, range, count, positions),
        }
    }

    /// Check whether a point at the positions of `range` passes.
    pub(crate) fn any(&self, range: Range<usize>) -> bool {
        match self {
            Matches::All => !range.is_empty(),
            Matches::Local { words, first } => {
                range_words(words, *first, range, false).any(|(_, bits)| bits != 0)
            }
            Matches::Shared(cached) => cached.any(range, true),
            Matches::Inverted(cached) => cached.any(range, false),
        }
    }
}

/// Sum the integer positions of the `count` points at the positions of `range` whose bit is set in
/// `words`, where bit 0 is the point at `first`. When more than half are set, it sums the points
/// whose bit is not set and takes them from the sum of all, so it reads at most half of the points.
fn sum_passing(
    words: &[u64],
    first: usize,
    range: Range<usize>,
    count: u32,
    positions: &Positions,
) -> [u128; 2] {
    let position = |leaf| positions.quantized(leaf);

    if count as usize * 2 > range.len() {
        let failing = sum_bits(words, first, range.clone(), true, position);

        sub(positions.sum_all(range), failing)
    } else {
        sum_bits(words, first, range, false, position)
    }
}

/// Run the filter on every point and yield the results as bits, 64 points per word. It does not
/// branch on what the filter returns, because the processor cannot predict a filter that keeps
/// points here and there, and a wrong guess per point costs more than the filter.
fn filter_bits<'p, P>(
    points: &'p [P],
    mut filter: impl FnMut(&P) -> bool + 'p,
) -> impl Iterator<Item = u64> + 'p {
    points.chunks(64).map(move |chunk| {
        chunk.iter().enumerate().fold(0, |word, (bit, point)| {
            word | (u64::from(filter(point)) << bit)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use crate::{test_points::load_spread_points, Error, Item, Options, Supercluster};

    /// Keeps about one point in three, here and there.
    fn every_third(point: &[f64; 2]) -> bool {
        (point[0] * 1e6) as i64 % 3 == 0
    }

    /// Keeps the points of the northern half.
    fn north(point: &[f64; 2]) -> bool {
        point[1] > 0.0
    }

    /// Keeps the points of the eastern half.
    fn east(point: &[f64; 2]) -> bool {
        point[0] > 0.0
    }

    /// The position, count, number of points and expansion zoom of every item of a tile, and the
    /// expansion zoom that `FilteredView::cluster_expansion_zoom` finds for every cluster.
    type Summary = Vec<(i32, i32, u32, usize, Option<u8>)>;

    /// Summarize the items of the tile `z`/`x`/`y` that `cached filter` keeps.
    fn summarize<'s, S: AsFilter<'s, [f64; 2]> + Copy>(
        supercluster: &'s Supercluster<[f64; 2]>,
        (z, x, y): (u8, u32, u32),
        cached_filter: S,
    ) -> Summary {
        supercluster
            .with_filter(cached_filter)
            .unwrap()
            .tile(z, x, y)
            .items
            .iter()
            .map(|item| {
                let expansion_zoom = match item.item() {
                    Item::Cluster(cluster) => Some(
                        supercluster
                            .with_filter(cached_filter)
                            .unwrap()
                            .cluster_expansion_zoom(cluster.id())
                            .unwrap(),
                    ),
                    Item::Point { .. } => None,
                };

                assert_eq!(item.expansion_zoom(), expansion_zoom);

                (
                    item.x(),
                    item.y(),
                    item.count(),
                    item.leaves().count(),
                    expansion_zoom,
                )
            })
            .collect()
    }

    /// Check that a combined filter gives the results of a cached filter, evaluated by the queries
    /// and cached_combination: the same number of points, and the same items in every tile up to
    /// zoom level 4.
    fn assert_same_results(
        supercluster: &Supercluster<[f64; 2]>,
        combined: &CombinedFilter<'_>,
        cached_filter: &CachedFilter,
    ) {
        let cached_combined = combined.cache();

        assert_eq!(format!("{cached_combined:?}"), format!("{cached_filter:?}"));

        for z in 0..=4 {
            for x in 0..1 << z {
                for y in 0..1 << z {
                    let expected = summarize(supercluster, (z, x, y), cached_filter);

                    assert_eq!(
                        summarize(supercluster, (z, x, y), combined),
                        expected,
                        "tile {z}/{x}/{y}"
                    );
                    assert_eq!(
                        summarize(supercluster, (z, x, y), &cached_combined),
                        expected,
                        "tile {z}/{x}/{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_debug_of_a_cached_filter() {
        // 130 points, so the bits spread over three words
        let points: Vec<[f64; 2]> = (0..130).map(|i| [f64::from(i), 0.0]).collect();
        let supercluster =
            Supercluster::load(Options::default(), points, |point| Some(*point)).unwrap();
        let cached_filter = supercluster.filter(|point| point[0] % 3.0 == 0.0).cache();

        // The output counts the points that pass instead of printing every bit
        assert_eq!(
            format!("{cached_filter:?}"),
            "CachedFilter { passing: 44, .. }"
        );
    }

    #[test]
    fn test_and_matches_a_filter_of_both_conditions() {
        let supercluster = load_spread_points(500);
        let (third, northern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
        );
        let selected = supercluster
            .filter(|point| every_third(point) && north(point))
            .cache();

        assert_same_results(&supercluster, &third.and(&northern), &selected);
    }

    #[test]
    fn test_or_matches_a_filter_of_either_condition() {
        let supercluster = load_spread_points(500);
        let (third, northern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
        );
        let selected = supercluster
            .filter(|point| every_third(point) || north(point))
            .cache();

        assert_same_results(&supercluster, &third.or(&northern), &selected);
    }

    #[test]
    fn test_and_with_a_negated_filter() {
        let supercluster = load_spread_points(500);
        let (third, northern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
        );
        let selected = supercluster
            .filter(|point| every_third(point) && !north(point))
            .cache();

        assert_same_results(&supercluster, &third.and(not(&northern)), &selected);
    }

    #[test]
    fn test_not_of_a_cached_filter() {
        // 500 points, so the last word has bits past the last point, which `not` must not count
        let supercluster = load_spread_points(500);
        let third = supercluster.filter(every_third).cache();
        let selected = supercluster.filter(|point| !every_third(point)).cache();

        assert_same_results(&supercluster, &not(&third), &selected);
        assert_eq!(not(&third).cache().count(), 500 - third.count());
    }

    #[test]
    fn test_not_of_a_negated_filter() {
        let supercluster = load_spread_points(500);
        let third = supercluster.filter(every_third).cache();

        assert_same_results(&supercluster, &not(not(&third)), &third);
    }

    #[test]
    fn test_or_with_negated_filters() {
        let supercluster = load_spread_points(500);
        let (third, northern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
        );
        let selected = supercluster
            .filter(|point| !every_third(point) || !north(point))
            .cache();

        assert_same_results(&supercluster, &not(&third).or(not(&northern)), &selected);
    }

    #[test]
    fn test_and_with_negated_filters() {
        let supercluster = load_spread_points(500);
        let (third, northern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
        );
        let selected = supercluster
            .filter(|point| !every_third(point) && !north(point))
            .cache();

        assert_same_results(&supercluster, &not(&third).and(not(&northern)), &selected);
    }

    #[test]
    fn test_not_of_a_combined_filter() {
        let supercluster = load_spread_points(500);
        let (third, northern, eastern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
            supercluster.filter(east).cache(),
        );
        let combined = eastern.and(not(third.or(&northern)));
        let selected = supercluster
            .filter(|point| east(point) && !(every_third(point) || north(point)))
            .cache();

        assert_same_results(&supercluster, &combined, &selected);
    }

    #[test]
    fn test_and_in_one_expression() {
        let supercluster = load_spread_points(500);
        let (third, northern, eastern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
            supercluster.filter(east).cache(),
        );

        // A combined filter takes the next cached filter by value, so a chain needs no variables
        let combined = third.or(&northern).and(&eastern);
        let selected = supercluster
            .filter(|point| (every_third(point) || north(point)) && east(point))
            .cache();

        assert_same_results(&supercluster, &combined, &selected);
    }

    #[test]
    fn test_and_of_a_combined_filter() {
        let supercluster = load_spread_points(500);
        let (third, northern, eastern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
            supercluster.filter(east).cache(),
        );
        let combined = third.and(northern.and(not(&eastern)));
        let selected = supercluster
            .filter(|point| every_third(point) && north(point) && !east(point))
            .cache();

        assert_same_results(&supercluster, &combined, &selected);
    }

    #[test]
    fn test_and_with_a_borrowed_combined_filter() {
        let supercluster = load_spread_points(500);
        let (third, northern, eastern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
            supercluster.filter(east).cache(),
        );
        let either = third.or(&northern);

        // A borrowed combined filter is copied into the new one, so it stays usable
        let combined = eastern.and(&either);
        let selected = supercluster
            .filter(|point| east(point) && (every_third(point) || north(point)))
            .cache();

        assert_same_results(&supercluster, &combined, &selected);
        assert_eq!(
            format!("{either:?}"),
            "CombinedFilter { cached_filters: 2, .. }"
        );
    }

    #[test]
    fn test_filtered_tile_with_a_temporary_combined_filter() {
        let supercluster = load_spread_points(500);
        let (third, northern) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
        );
        let selected = supercluster
            .filter(|point| every_third(point) && north(point))
            .cache();

        // The items borrow the cached filters, not the view or the combined filter, so they outlive
        // both
        let items = supercluster
            .with_filter(third.and(&northern))
            .unwrap()
            .tile(0, 0, 0)
            .items;
        let expected = supercluster
            .with_filter(&selected)
            .unwrap()
            .tile(0, 0, 0)
            .items;
        let summary = |items: &[crate::TileItem<'_, [f64; 2]>]| -> Vec<(i32, i32, u32)> {
            items
                .iter()
                .map(|item| (item.x(), item.y(), item.count()))
                .collect()
        };

        assert!(!items.is_empty());
        assert_eq!(summary(&items), summary(&expected));
    }

    #[test]
    fn test_filtered_tile_with_cached_filters_behind_an_arc_or_a_box() {
        let supercluster = load_spread_points(500);
        let third = Arc::new(supercluster.filter(every_third).cache());
        let northern = Box::new(supercluster.filter(north).cache());
        let selected = supercluster
            .filter(|point| every_third(point) && north(point))
            .cache();

        // The queries and the operators take them as they are
        assert_eq!(
            summarize(&supercluster, (1, 0, 0), &third),
            summarize(&supercluster, (1, 0, 0), third.as_ref())
        );
        assert_same_results(&supercluster, &third.and(&northern), &selected);
    }

    #[test]
    fn test_cache_does_not_keep_the_positions_of_a_dropped_supercluster() {
        let supercluster = load_spread_points(500);
        let cached_filter = supercluster.filter(every_third).cache();
        let positions = Arc::downgrade(supercluster.positions());

        drop(supercluster);

        // The positions are freed, and computing a combined filter still works
        assert!(positions.upgrade().is_none());

        let cached_combined = cached_filter.and(&cached_filter).cache();

        assert_eq!(format!("{cached_combined:?}"), format!("{cached_filter:?}"));

        // A supercluster with the same points loaded again is another one, which rejects both
        let reloaded = load_spread_points(500);

        for cached_filter in [&cached_filter, &cached_combined] {
            assert!(matches!(
                reloaded.with_filter(cached_filter),
                Err(Error::ForeignCachedFilter)
            ));
        }
    }

    #[test]
    fn test_filtered_tile_with_a_cached_filter_of_a_clone() {
        let supercluster = load_spread_points(500);
        let cached_filter = supercluster.filter(every_third).cache();
        let clone = supercluster.clone();

        // A clone shares the positions, so it accepts the cached filters of the original
        assert_eq!(
            summarize(&clone, (0, 0, 0), &cached_filter),
            summarize(&supercluster, (0, 0, 0), &cached_filter)
        );
    }

    #[test]
    fn test_cache_of_a_single_cached_filter() {
        let supercluster = load_spread_points(130);
        let cached_filter = supercluster.filter(every_third).cache();

        assert_same_results(
            &supercluster,
            &CombinedFilter::from(&cached_filter),
            &cached_filter,
        );
    }

    #[test]
    fn test_debug_of_a_combined_filter() {
        let supercluster = load_spread_points(10);
        let (third, northern, all) = (
            supercluster.filter(every_third).cache(),
            supercluster.filter(north).cache(),
            supercluster.filter(|_| true).cache(),
        );

        // A combined filter computes nothing, so it tells how many cached filters it combines
        assert_eq!(
            format!("{:?}", third.or(&northern).and(&all)),
            "CombinedFilter { cached_filters: 3, .. }"
        );
    }

    #[test]
    fn test_and_with_a_cached_filter_of_another_supercluster() {
        let small = load_spread_points(10);
        let large = load_spread_points(500);
        let small_cached_filter = small.filter(|_| true).cache();
        let large_cached_filter = large.filter(|_| true).cache();

        // The words that the smaller cached filter lacks count as no bit set
        assert_eq!(
            format!(
                "{:?}",
                large_cached_filter.and(&small_cached_filter).cache()
            ),
            "CachedFilter { passing: 10, .. }"
        );
        assert_eq!(
            format!(
                "{:?}",
                large_cached_filter.and(not(&small_cached_filter)).cache()
            ),
            "CachedFilter { passing: 490, .. }"
        );

        // Inverted, the words it lacks have every bit set, as when `not` inverts them on its own
        let none = large.filter(|_| false).cache();

        for combined in [
            none.or(not(&small_cached_filter)),
            none.or(not(&small_cached_filter).and(&large_cached_filter)),
        ] {
            assert_eq!(
                format!("{:?}", combined.cache()),
                "CachedFilter { passing: 490, .. }"
            );
        }

        // Computing does not panic, and the result belongs to no supercluster, so every query
        // rejects it, as it rejects the combined filter itself
        let cached_combined = small_cached_filter.or(&large_cached_filter).cache();

        for supercluster in [&small, &large] {
            assert!(matches!(
                supercluster.with_filter(&cached_combined),
                Err(Error::ForeignCachedFilter)
            ));
            assert!(matches!(
                supercluster.with_filter(small_cached_filter.and(&large_cached_filter)),
                Err(Error::ForeignCachedFilter)
            ));
        }
    }

    #[test]
    fn test_and_without_points() {
        let supercluster = load_spread_points(0);
        let cached_filter = supercluster.filter(|_| true).cache();
        let combined = cached_filter.and(&cached_filter);

        assert_eq!(
            format!("{:?}", combined.cache()),
            "CachedFilter { passing: 0, .. }"
        );
        assert!(supercluster
            .with_filter(&combined)
            .unwrap()
            .tile(0, 0, 0)
            .items
            .is_empty());
    }

    #[test]
    fn test_first_finds_the_first_point_that_passes_or_fails() {
        // Runs of points that pass and fail longer than a word, so a search skips whole words, and
        // a last word that the points do not fill
        let passes = |point: usize| (70..130).contains(&point) || (point >= 140 && point % 3 == 0);
        let points: usize = 200;
        let words = (0..points.div_ceil(64))
            .map(|word| {
                (0..64)
                    .filter(|bit| word * 64 + bit < points && passes(word * 64 + bit))
                    .fold(0, |bits, bit| bits | 1 << bit)
            })
            .collect();
        let cached_filter = CachedFilter::new(words, points, None);

        // The search over the counts finds what a scan of every point finds, in every range
        for start in 0..=points {
            for end in start..=points {
                for pass in [true, false] {
                    assert_eq!(
                        cached_filter.first(start..end, pass),
                        (start..end).find(|&point| passes(point) == pass),
                        "range {start}..{end}, pass {pass}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_not_without_points() {
        let supercluster = load_spread_points(0);
        let cached_filter = supercluster.filter(|_| false).cache();
        let negated = not(&cached_filter);

        assert_eq!(
            format!("{:?}", negated.cache()),
            "CachedFilter { passing: 0, .. }"
        );
        assert!(supercluster
            .with_filter(&negated)
            .unwrap()
            .tile(0, 0, 0)
            .items
            .is_empty());
    }

    #[test]
    fn test_not_with_one_point() {
        let supercluster = load_spread_points(1);
        let (all, none) = (
            supercluster.filter(|_| true).cache(),
            supercluster.filter(|_| false).cache(),
        );

        // The point fails `not(&all)`, and passes `not(&none)` on its own
        assert_eq!(not(&all).cache().count(), 0);
        assert!(supercluster
            .with_filter(not(&all))
            .unwrap()
            .tile(0, 0, 0)
            .items
            .is_empty());
        assert_same_results(&supercluster, &not(&none), &all);
    }
}
