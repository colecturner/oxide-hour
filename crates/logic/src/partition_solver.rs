// Based on EA's PartitionSolver.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PartitionSolver`, whose `PREFER_FAST_SOLUTION` is the only way it solves.

/// `PartitionSolver::solve`: the largest entries first, each into the first
/// of the largest spaces that still has room; what fits nowhere is skipped.
///
/// The original's `std::sort` keeps equal items in order up to the 16 items
/// its insertion sort handles, as this one always does; above that, equal
/// items could come out differently.
pub fn solve<T: Copy>(entries: &[(T, i32)], spaces: &[(T, i32)]) -> Vec<(T, T)> {
    let mut entries = entries.to_vec();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let mut spaces = spaces.to_vec();
    spaces.sort_by_key(|space| std::cmp::Reverse(space.1));
    let mut solution = Vec::new();
    for (entry, size) in entries {
        if let Some(space) = spaces.iter_mut().find(|space| size <= space.1) {
            space.1 -= size;
            solution.push((entry, space.0));
        }
    }
    solution
}

#[cfg(test)]
mod tests {
    use super::solve;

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
}
