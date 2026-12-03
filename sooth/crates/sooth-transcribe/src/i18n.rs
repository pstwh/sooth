sooth_i18n::catalog!();

#[cfg(test)]
mod tests {
    #[test]
    fn translations_are_complete() {
        let problems = sooth_i18n::check::problems(super::catalog(), concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
