//! Finding the merge that brought a failure in: a walk for tests that can be
//! told apart, a bisection for a step that only passes or fails (spec 016).
//!
//! Both are pure functions over a closure that runs the step at one of
//! `points` merges, counted from 0 in merge order.

use crate::core::errors::Result;

/// Runs the points in order until every wanted test has failed once: for each
/// of `wanted` the first point it fails at, or `None`. `run` gets the point
/// and the tests still open, and returns the tests that failed there.
pub fn walk<T: Clone + PartialEq>(
    points: usize,
    wanted: &[T],
    mut run: impl FnMut(usize, &[T]) -> Result<Vec<T>>,
) -> Result<Vec<Option<usize>>> {
    let mut found = vec![None; wanted.len()];
    for point in 0..points {
        let open: Vec<T> = wanted
            .iter()
            .zip(&found)
            .filter(|(_, at)| at.is_none())
            .map(|(test, _)| test.clone())
            .collect();
        if open.is_empty() {
            break;
        }
        let failed = run(point, &open)?;
        for (test, at) in wanted.iter().zip(&mut found) {
            if at.is_none() && failed.contains(test) {
                *at = Some(point);
            }
        }
    }
    Ok(found)
}

/// The first point that fails, taking every point after a failing one as
/// failing too. The tree after the last point is known to fail, so `None`
/// means that no point does. At most [`most_runs`] runs.
pub fn bisect(points: usize, mut fails: impl FnMut(usize) -> Result<bool>) -> Result<Option<usize>> {
    let (mut low, mut high) = (0, points);
    while low < high {
        let middle = low + (high - low) / 2;
        if fails(middle)? {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    Ok((low < points).then_some(low))
}

/// The most runs [`bisect`] still needs when `known` answers some points
/// already: `ceil(log2(points + 1))` when it answers none.
pub fn most_runs(points: usize, known: impl Fn(usize) -> Option<bool>) -> usize {
    fn most(low: usize, high: usize, known: &impl Fn(usize) -> Option<bool>) -> usize {
        if low >= high {
            return 0;
        }
        let middle = low + (high - low) / 2;
        match known(middle) {
            Some(true) => most(low, middle, known),
            Some(false) => most(middle + 1, high, known),
            None => 1 + most(low, middle, known).max(most(middle + 1, high, known)),
        }
    }
    most(0, points, &known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::errors::Error;

    /// The points run, each with the tests open at it.
    type Asked = Vec<(usize, Vec<String>)>;

    /// Walks points that fail the listed tests; the points run and the tests open at each.
    fn walked(failing: &[&[&str]], wanted: &[&'static str]) -> (Vec<Option<usize>>, Asked) {
        let mut ran = Vec::new();
        let found = walk(failing.len(), wanted, |point, open| {
            ran.push((point, open.iter().map(|t| t.to_string()).collect()));
            Ok(wanted.iter().copied().filter(|t| failing[point].contains(t)).collect())
        })
        .unwrap();
        (found, ran)
    }

    fn ran(all: &[(usize, &[&str])]) -> Asked {
        all.iter()
            .map(|(point, open)| (*point, open.iter().map(|t| t.to_string()).collect()))
            .collect()
    }

    #[test]
    fn a_walk_goes_in_merge_order_and_ends_when_every_test_was_found() {
        // The third point is never run, and `a` is no longer asked for at the second.
        assert_eq!(
            walked(&[&["a"], &["a", "b"], &["a", "b"]], &["b", "a"]),
            (vec![Some(1), Some(0)], ran(&[(0, &["b", "a"]), (1, &["b"])]))
        );
    }

    #[test]
    fn a_walk_goes_on_past_a_point_where_nothing_loads_and_to_the_end_for_a_test_that_never_fails() {
        assert_eq!(
            walked(&[&[], &["a", "other"], &[]], &["a", "never"]),
            (
                vec![Some(1), None],
                ran(&[(0, &["a", "never"]), (1, &["a", "never"]), (2, &["never"])])
            )
        );
        assert_eq!(walked(&[&["a"]], &[]), (vec![], vec![]));
        assert_eq!(walked(&[], &["a"]), (vec![None], vec![]));
    }

    #[test]
    fn a_bisection_finds_every_answer_within_its_bound() {
        for points in 0..=12usize {
            let bound = ((points + 1) as f64).log2().ceil() as usize;
            assert_eq!(most_runs(points, |_| None), bound, "{points} points");
            for first in 0..=points {
                let mut runs = Vec::new();
                let found = bisect(points, |point| {
                    runs.push(point);
                    Ok(point >= first)
                })
                .unwrap();
                assert_eq!(found, (first < points).then_some(first), "{first} of {points}");
                assert!(runs.len() <= bound, "{first} of {points}: {runs:?}");
                assert!(runs.iter().all(|p| *p < points), "{runs:?}");
            }
        }
        assert_eq!(most_runs(11, |_| None), 4);
    }

    #[test]
    fn a_point_that_is_known_takes_no_run() {
        // Of three points, the middle one is asked first.
        assert_eq!(most_runs(3, |p| (p == 1).then_some(true)), 1);
        assert_eq!(most_runs(3, |p| (p == 0).then_some(false)), 2);
        assert_eq!(most_runs(3, |p| Some(p == 2)), 0);
    }

    #[test]
    fn an_error_ends_the_search() {
        let mut runs = 0;
        let walked = walk(3, &["a"], |_, _| {
            runs += 1;
            Err(Error::msg("gone"))
        });
        assert_eq!(walked.unwrap_err().to_string(), "gone");
        let bisected = bisect(3, |_| {
            runs += 1;
            Err(Error::msg("gone"))
        });
        assert_eq!(bisected.unwrap_err().to_string(), "gone");
        assert_eq!(runs, 2);
    }
}
