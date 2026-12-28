//! A table's columns lined up for a terminal.

/// util-linux `column -t -s $'\t'`: each cell but a row's last padded to its column's widest, in
/// codepoints, the cells joined by two spaces.
pub fn aligned(rows: &[Vec<String>]) -> Vec<String> {
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        for (i, c) in row.iter().enumerate() {
            let n = c.chars().count();
            match widths.get_mut(i) {
                Some(w) => *w = (*w).max(n),
                None => widths.push(n),
            }
        }
    }
    let line = |row: &Vec<String>| {
        let last = row.len().saturating_sub(1);
        let cell = |(i, c): (usize, &String)| match i == last {
            true => c.clone(),
            false => format!("{c:<w$}", w = widths[i]),
        };
        row.iter()
            .enumerate()
            .map(cell)
            .collect::<Vec<_>>()
            .join("  ")
    };
    rows.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_keeps_empty_cells_as_util_linux_column_does() {
        let rows = [["a", "", "b"], ["ccc", "d", ""]].map(|r| r.map(String::from).to_vec());
        assert_eq!(aligned(&rows), ["a       b", "ccc  d  "]);
    }
}
