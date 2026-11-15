// Based on EA's PartitionSolver.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PartitionSolver`, whose `PREFER_FAST_SOLUTION` is the only way it solves.

/// `PartitionSolver::solve`: the largest entries first, each into the first
/// of the largest spaces that still has room; what fits nowhere is skipped.
///
/// Both lists are ordered by the original's `std::sort(..., greater_than)`
/// as the retail build compiles it ([`vc6_sort`]), which is not stable:
/// above 16 items its partitioning reorders equal sizes (it reverses a run
/// of equal ones), so which of many same-sized units get the last places
/// follows it.
pub fn solve<T: Copy>(entries: &[(T, i32)], spaces: &[(T, i32)]) -> Vec<(T, T)> {
    let greater_than = |a: &(T, i32), b: &(T, i32)| a.1 > b.1;
    let mut entries = entries.to_vec();
    vc6_sort(&mut entries, &greater_than);
    let mut spaces = spaces.to_vec();
    vc6_sort(&mut spaces, &greater_than);
    let mut solution = Vec::new();
    for (entry, size) in entries {
        if let Some(space) = spaces.iter_mut().find(|space| size <= space.1) {
            space.1 -= size;
            solution.push((entry, space.0));
        }
    }
    solution
}

/// `_SORT_MAX`: ranges this long or shorter are left to the insertion sort.
const SORT_MAX: usize = 16;

/// `std::sort(first, last, pred)` from the VC6 (Dinkumware) `<algorithm>`
/// the retail game is built with: `_Sort` partitions any range longer than
/// `_SORT_MAX` around the median of its first, middle and last items
/// (`_Median`, `_Unguarded_partition`), recursing into the shorter side and
/// looping on the longer, then one `_Insertion_sort` finishes the whole
/// range.
fn vc6_sort<V: Copy>(v: &mut [V], less: &impl Fn(&V, &V) -> bool) {
    vc6_sort_ranges(v, less);
    insertion_sort(v, less);
}

/// `_Sort`.
fn vc6_sort_ranges<V: Copy>(v: &mut [V], less: &impl Fn(&V, &V) -> bool) {
    let (mut first, mut last) = (0, v.len());
    while last - first > SORT_MAX {
        let pivot = median(v[first], v[first + (last - first) / 2], v[last - 1], less);
        let mid = unguarded_partition(v, first, last, pivot, less);
        if last - mid <= mid - first {
            vc6_sort_ranges(&mut v[mid..last], less);
            last = mid;
        } else {
            vc6_sort_ranges(&mut v[first..mid], less);
            first = mid;
        }
    }
}

/// `_Median`: the middle of three values.
fn median<V: Copy>(x: V, y: V, z: V, less: &impl Fn(&V, &V) -> bool) -> V {
    if less(&x, &y) {
        if less(&y, &z) {
            y
        } else if less(&x, &z) {
            z
        } else {
            x
        }
    } else if less(&x, &z) {
        x
    } else if less(&y, &z) {
        z
    } else {
        y
    }
}

/// `_Unguarded_partition`: items before the pivot from the front and after
/// it from the back are swapped until the two scans meet; returns where
/// the second part starts.
fn unguarded_partition<V: Copy>(
    v: &mut [V],
    mut first: usize,
    mut last: usize,
    pivot: V,
    less: &impl Fn(&V, &V) -> bool,
) -> usize {
    loop {
        while less(&v[first], &pivot) {
            first += 1;
        }
        last -= 1;
        while less(&pivot, &v[last]) {
            last -= 1;
        }
        if last <= first {
            return first;
        }
        v.swap(first, last);
        first += 1;
    }
}

/// `_Insertion_sort`: each item goes before the first if it is less than
/// it, otherwise back past the items it is less than (`_Unguarded_insert`).
fn insertion_sort<V: Copy>(v: &mut [V], less: &impl Fn(&V, &V) -> bool) {
    for m in 1..v.len() {
        let value = v[m];
        if less(&value, &v[0]) {
            v.copy_within(0..m, 1);
            v[0] = value;
        } else {
            let mut at = m;
            while less(&value, &v[at - 1]) {
                v[at] = v[at - 1];
                at -= 1;
            }
            v[at] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{solve, vc6_sort};

    #[test]
    fn the_largest_entries_go_first_into_the_largest_spaces_and_the_rest_are_skipped() {
        let solution = solve(
            &[(1, 1), (2, 3), (3, 2), (4, 9), (5, 1)],
            &[(10, 2), (11, 4)],
        );
        assert_eq!(solution, [(2, 11), (3, 10), (1, 11)]);
    }

    #[test]
    fn an_entry_of_no_size_fits_even_a_full_space() {
        assert_eq!(solve(&[(1, 2), (2, 0)], &[(10, 2)]), [(1, 10), (2, 10)]);
    }

    /// Up to 16 equal items keep their order; the partition step above
    /// that reverses a run of equal ones.
    #[test]
    fn more_than_sixteen_equal_sizes_are_reordered_as_retail_does() {
        let short: Vec<(u32, i32)> = (0..16).map(|i| (i, 1)).collect();
        let order: Vec<u32> = solve(&short, &[(99, 16)]).iter().map(|s| s.0).collect();
        assert_eq!(order, (0..16).collect::<Vec<_>>());
        // ShockWave s3 frame 11871: 13 infantry then 5 drones, all one
        // slot, into 13 places; retail sent the 5 drones and the last 8
        // infantry, last first.
        let long: Vec<(u32, i32)> = (0..18).map(|i| (i, 1)).collect();
        let order: Vec<u32> = solve(&long, &[(99, 13)]).iter().map(|s| s.0).collect();
        assert_eq!(order, [17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5]);
    }

    #[test]
    fn the_sort_orders_by_the_predicate() {
        let mut v: Vec<i32> = (0..100).map(|i| (i * 37 + 11) % 101).collect();
        vc6_sort(&mut v, &|a: &i32, b: &i32| a < b);
        let mut sorted = v.clone();
        sorted.sort();
        assert_eq!(v, sorted);
    }
}
