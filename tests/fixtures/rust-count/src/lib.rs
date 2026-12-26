pub fn count_lines(input: &str) -> usize {
    input.lines().filter(|line| !line.trim().is_empty()).count()
}

#[cfg(test)]
mod tests {
    use super::count_lines;

    #[test]
    fn counts_only_nonblank_lines() {
        assert_eq!(count_lines("one\r\n \t\r\ntwo\n"), 2);
        assert_eq!(count_lines(""), 0);
    }
}
