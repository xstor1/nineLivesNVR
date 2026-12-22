//! Pairs detections with known objects so that the total similarity is highest.

/// Hungarian algorithm with potentials, O(n²m). `similarity[row][column]`.
/// Pairs below `lowest` are not made.
pub fn assign(similarity: &[Vec<f32>], lowest: f32) -> Vec<(usize, usize)> {
    let rows = similarity.len();
    let columns = similarity.first().map_or(0, Vec::len);
    if columns == 0 {
        return Vec::new();
    }
    if rows > columns {
        let turned: Vec<Vec<f32>> = (0..columns)
            .map(|c| similarity.iter().map(|row| row[c]).collect())
            .collect();
        let pairs = assign(&turned, lowest);
        return pairs.into_iter().map(|(c, r)| (r, c)).collect();
    }
    // A pair that is not allowed is as good as none.
    let cost = |r: usize, c: usize| {
        let s = similarity[r][c];
        if s >= lowest { -f64::from(s) } else { 0.0 }
    };
    // Rows and columns count from 1, 0 stands for "none".
    let (mut u, mut v) = (vec![0.0; rows + 1], vec![0.0; columns + 1]);
    let (mut row_of, mut way) = (vec![0; columns + 1], vec![0; columns + 1]);
    for row in 1..=rows {
        row_of[0] = row;
        let mut column = 0;
        let mut smallest = vec![f64::INFINITY; columns + 1];
        let mut used = vec![false; columns + 1];
        loop {
            used[column] = true;
            let (r, mut delta, mut next) = (row_of[column], f64::INFINITY, 0);
            for c in 1..=columns {
                if used[c] {
                    continue;
                }
                let reduced = cost(r - 1, c - 1) - u[r] - v[c];
                if reduced < smallest[c] {
                    (smallest[c], way[c]) = (reduced, column);
                }
                if smallest[c] < delta {
                    (delta, next) = (smallest[c], c);
                }
            }
            for c in 0..=columns {
                if used[c] {
                    u[row_of[c]] += delta;
                    v[c] -= delta;
                } else {
                    smallest[c] -= delta;
                }
            }
            column = next;
            if row_of[column] == 0 {
                break;
            }
        }
        while column != 0 {
            row_of[column] = row_of[way[column]];
            column = way[column];
        }
    }
    (1..=columns)
        .filter(|c| row_of[*c] != 0)
        .map(|c| (row_of[c] - 1, c - 1))
        .filter(|(r, c)| similarity[*r][*c] >= lowest)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut pairs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
        pairs.sort_unstable();
        pairs
    }

    #[test]
    fn the_best_total_wins() {
        // Taking the best pair first would leave the other two with nothing.
        let s = vec![vec![0.9, 0.8], vec![0.8, 0.0]];
        assert_eq!(sorted(assign(&s, 0.1)), [(0, 1), (1, 0)]);
    }

    #[test]
    fn unlike_things_stay_alone() {
        assert!(assign(&[], 0.1).is_empty());
        assert!(assign(&[vec![], vec![]], 0.1).is_empty());
        assert_eq!(assign(&[vec![0.05, 0.0, 0.3]], 0.1), [(0, 2)]);
        assert_eq!(assign(&[vec![0.05], vec![0.2], vec![0.0]], 0.1), [(1, 0)]);
        assert!(assign(&[vec![0.05]], 0.1).is_empty());
    }

    #[test]
    fn is_as_good_as_trying_everything() {
        fn best(s: &[Vec<f32>], row: usize, used: &mut Vec<bool>) -> f32 {
            let Some(line) = s.get(row) else { return 0.0 };
            let mut top = best(s, row + 1, used);
            for (c, value) in line.iter().enumerate() {
                if !used[c] && *value >= 0.3 {
                    used[c] = true;
                    top = top.max(value + best(s, row + 1, used));
                    used[c] = false;
                }
            }
            top
        }
        let mut state = 1u32;
        for round in 0..300 {
            let (rows, columns) = (1 + round % 5, 1 + round / 5 % 5);
            let s: Vec<Vec<f32>> = (0..rows)
                .map(|_| {
                    let mut next = || {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (state >> 16) as f32 / 65536.0
                    };
                    (0..columns).map(|_| next()).collect()
                })
                .collect();
            let pairs = assign(&s, 0.3);
            let total: f32 = pairs.iter().map(|(r, c)| s[*r][*c]).sum();
            let want = best(&s, 0, &mut vec![false; columns]);
            assert!(
                (total - want).abs() < 1e-4,
                "{s:?}: {total} instead of {want}"
            );
        }
    }
}
