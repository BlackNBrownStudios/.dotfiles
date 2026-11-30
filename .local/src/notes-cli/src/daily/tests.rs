mod notes;
mod pages;

use super::*;

fn profile(root: &str) -> Profile {
    crate::config::test_profile(root)
}

use crate::md::date as d;

fn v(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|s| s.to_string()).collect()
}
