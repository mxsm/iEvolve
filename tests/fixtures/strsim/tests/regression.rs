extern crate strsim;

fn check_distance(score: fn(&str, &str) -> f64) {
    // Four matches, four matched characters out of order, two transpositions.
    // Rename every character for a second case with the same match windows.
    for (left, right) in [("a jke", "jane a k"), ("猫雪星山川", "星猫水川雪猫雪山")] {
        for (a, b) in [(left, right), (right, left)] {
            let actual = score(a, b);
            assert!((actual - 0.6).abs() < 1e-12, "{:?}, {:?} scored {}", a, b, actual);
        }
    }
}

#[test]
fn jaro_counts_both_transpositions() {
    check_distance(strsim::jaro);
}

#[test]
fn winkler_counts_both_transpositions() {
    check_distance(strsim::jaro_winkler);
}
