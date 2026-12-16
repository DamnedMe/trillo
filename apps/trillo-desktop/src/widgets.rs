//! Which widgets the right-hand column shows on this computer, and in what
//! order: chosen with "Modifica widget" and kept in the settings by name,
//! so that a widget added in a later version does not shift the others.

/// The widgets by their number in the window: 0 next meeting, 1 poll,
/// 2 files, 3 the team now, 4 links.
pub const NAMES: [&str; 5] = ["riunione", "sondaggio", "file", "team", "link"];

/// What a new installation shows: the three widgets Trillo always had.
pub fn default_names() -> Vec<String> {
    NAMES[..3].iter().map(|s| s.to_string()).collect()
}

/// The saved names as numbers, in order; unknown and repeated names are
/// left out.
pub fn order(saved: &[String]) -> Vec<i32> {
    let mut out = Vec::new();
    for name in saved {
        if let Some(i) = NAMES.iter().position(|n| n == name) {
            let i = i as i32;
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out
}

/// The numbers as names, to be saved.
pub fn names(order: &[i32]) -> Vec<String> {
    order
        .iter()
        .filter_map(|&i| NAMES.get(i as usize))
        .map(|s| s.to_string())
        .collect()
}

/// The widgets not shown, in their usual order: what "Aggiungi" offers.
pub fn hidden(order: &[i32]) -> Vec<i32> {
    (0..NAMES.len() as i32)
        .filter(|i| !order.contains(i))
        .collect()
}

/// Where a widget lands when it is dropped `dy` pixels away from where it
/// was: before the first of the others whose middle is below its own.
/// `heights` are the heights of the widgets in the column, in order (0 for
/// one that has nothing to show).
pub fn drop_target(heights: &[f32], from: usize, dy: f32) -> usize {
    if from >= heights.len() {
        return from;
    }
    let tops: Vec<f32> = heights
        .iter()
        .scan(0.0, |top, h| {
            let at = *top;
            *top += h;
            Some(at)
        })
        .collect();
    let middle = tops[from] + dy + heights[from] / 2.0;
    (0..heights.len())
        .filter(|&j| j != from)
        .filter(|&j| tops[j] + heights[j] / 2.0 < middle)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_skip_what_is_unknown() {
        let saved: Vec<String> = ["link", "boh", "riunione", "link"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(order(&saved), vec![4, 0]);
        assert_eq!(names(&[4, 0]), vec!["link", "riunione"]);
        assert_eq!(order(&default_names()), vec![0, 1, 2]);
    }

    #[test]
    fn hidden_are_the_others_in_their_usual_order() {
        assert_eq!(hidden(&[2, 0]), vec![1, 3, 4]);
        assert_eq!(hidden(&[0, 1, 2, 3, 4]), Vec::<i32>::new());
    }

    #[test]
    fn dropping_moves_past_the_middles_it_crosses() {
        let h = [200.0, 150.0, 100.0];
        // A small drag leaves it where it was.
        assert_eq!(drop_target(&h, 0, 40.0), 0);
        // Past the middle of the second (200 + 75), not of the third.
        assert_eq!(drop_target(&h, 0, 200.0), 1);
        assert_eq!(drop_target(&h, 0, 400.0), 2);
        // Upwards.
        assert_eq!(drop_target(&h, 2, -60.0), 2);
        assert_eq!(drop_target(&h, 2, -150.0), 1);
        assert_eq!(drop_target(&h, 2, -400.0), 0);
        // A widget with nothing to show has no height.
        assert_eq!(drop_target(&[200.0, 0.0, 100.0], 2, -10.0), 2);
        assert_eq!(drop_target(&[200.0, 0.0, 100.0], 2, -60.0), 1);
    }
}
