#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_find_files() {
        let hits = find_files(Path::new("src"), "calc.rs", 20);
        assert!(hits.iter().any(|h| h.path.ends_with("calc.rs")));
    }
    #[test]
    fn test_find_files_with_text_query() {
        let hits = find_files(Path::new("src"), "text:calc", 20);
        assert!(hits.iter().any(|h| h.matched_line.is_some()));
    }
    #[test]
    fn test_folder_usage() {
        let items = folder_usage(Path::new("src"));
        assert!(!items.is_empty());
    }
}