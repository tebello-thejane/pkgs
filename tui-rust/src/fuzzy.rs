//! Case-insensitive subsequence matching with a four-step rank (SPEC-tui §7).
//!
//! A row matches when its name or any of its `bins` matches. Rows are ranked exact,
//! prefix, contiguous substring, subsequence; the caller breaks ties with the active sort.
//! The matched character positions are kept so the table can highlight them.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    Exact,
    Prefix,
    Substring,
    Subsequence,
}

/// A filter string, lowercased once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    chars: Vec<char>,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Query {
    pub fn new(text: &str) -> Self {
        Query {
            chars: text.trim().chars().map(lower).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
}

/// How one string matched: the rank and the matched character indices.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub rank: Rank,
    pub positions: Vec<usize>,
}

/// Match `query` against one candidate. An empty query matches nothing here; the caller
/// treats an empty filter as "show every row".
pub fn match_str(query: &Query, candidate: &str) -> Option<Hit> {
    let q = &query.chars;
    if q.is_empty() {
        return None;
    }
    let c: Vec<char> = candidate.chars().map(lower).collect();
    if c.len() < q.len() {
        return None;
    }
    if let Some(start) = c.windows(q.len()).position(|w| w == q.as_slice()) {
        let rank = if start == 0 && c.len() == q.len() {
            Rank::Exact
        } else if start == 0 {
            Rank::Prefix
        } else {
            Rank::Substring
        };
        return Some(Hit {
            rank,
            positions: (start..start + q.len()).collect(),
        });
    }
    let mut positions = Vec::with_capacity(q.len());
    let mut next = 0;
    for (i, ch) in c.iter().enumerate() {
        if next < q.len() && *ch == q[next] {
            positions.push(i);
            next += 1;
        }
    }
    (next == q.len()).then_some(Hit {
        rank: Rank::Subsequence,
        positions,
    })
}

/// Which field of a row carried the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Bin(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowHit {
    pub rank: Rank,
    pub field: Field,
    pub positions: Vec<usize>,
}

/// Best match over a row's name and bins. The name wins a tie, so the highlight lands
/// on the column the user is reading.
pub fn match_row(query: &Query, name: &str, bins: &[String]) -> Option<RowHit> {
    let mut best: Option<RowHit> = match_str(query, name).map(|h| RowHit {
        rank: h.rank,
        field: Field::Name,
        positions: h.positions,
    });
    for (i, bin) in bins.iter().enumerate() {
        if best.as_ref().is_some_and(|b| b.rank == Rank::Exact) {
            break;
        }
        if let Some(h) = match_str(query, bin)
            && best.as_ref().is_none_or(|b| h.rank < b.rank)
        {
            best = Some(RowHit {
                rank: h.rank,
                field: Field::Bin(i),
                positions: h.positions,
            });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(q: &str, c: &str) -> Option<Rank> {
        match_str(&Query::new(q), c).map(|h| h.rank)
    }

    #[test]
    fn ranks() {
        let cases = [
            ("ekphos", "ekphos", Some(Rank::Exact)),
            ("EKPHOS", "ekphos", Some(Rank::Exact)),
            ("ekp", "ekphos", Some(Rank::Prefix)),
            ("pho", "ekphos", Some(Rank::Substring)),
            ("cmn", "claude-monitor", Some(Rank::Subsequence)),
            ("eks", "ekphos", Some(Rank::Subsequence)),
            ("xyz", "ekphos", None),
            ("ekphoss", "ekphos", None),
            ("", "ekphos", None),
            ("  rg ", "rg", Some(Rank::Exact)),
        ];
        for (q, c, want) in cases {
            assert_eq!(rank(q, c), want, "{q:?} against {c:?}");
        }
    }

    #[test]
    fn positions_mark_the_matched_characters() {
        let hit = match_str(&Query::new("cmn"), "claude-monitor").unwrap();
        assert_eq!(hit.positions, vec![0, 7, 9]);
        let hit = match_str(&Query::new("pho"), "ekphos").unwrap();
        assert_eq!(hit.positions, vec![2, 3, 4]);
    }

    #[test]
    fn row_matches_through_bins_and_prefers_the_better_rank() {
        let bins = vec!["rg".to_string()];
        let hit = match_row(&Query::new("rg"), "ripgrep", &bins).unwrap();
        assert_eq!(hit.rank, Rank::Exact);
        assert_eq!(hit.field, Field::Bin(0));

        let hit = match_row(&Query::new("rip"), "ripgrep", &bins).unwrap();
        assert_eq!(hit.field, Field::Name);
        assert_eq!(hit.rank, Rank::Prefix);

        assert!(match_row(&Query::new("zzz"), "ripgrep", &bins).is_none());
    }

    #[test]
    fn name_wins_a_tie() {
        let bins = vec!["glow".to_string()];
        let hit = match_row(&Query::new("glow"), "glow", &bins).unwrap();
        assert_eq!(hit.field, Field::Name);
    }

    #[test]
    fn two_thousand_rows_filter_well_inside_a_frame() {
        let names: Vec<String> = (0..2000).map(|i| format!("package-name-{i}")).collect();
        let q = Query::new("pkn9");
        let start = std::time::Instant::now();
        let hits = names.iter().filter(|n| match_str(&q, n).is_some()).count();
        let elapsed = start.elapsed();
        assert!(hits > 0);
        assert!(elapsed.as_millis() < 16, "took {elapsed:?}");
    }
}
