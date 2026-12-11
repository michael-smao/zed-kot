//! Hunk grouping logic carried over from `vs-kot` (`changeReviewGroups.ts`).
//!
//! Adjacent hunks separated by `MAX_UNCHANGED_LINES_INSIDE_CHANGE` (10) lines
//! or fewer belong to a single review decision with one pair of inline buttons.

/// Maximum number of unchanged lines between two hunks that still merge into
/// one review change group.
pub const MAX_UNCHANGED_LINES_INSIDE_CHANGE: u32 = 10;

/// One underlying git diff hunk in 0-based buffer row coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HunkSpan {
    pub start_row: u32,
    pub end_row_exclusive: u32,
    pub hunk_index: usize,
}

/// One grouped review decision spanning one or more nearby hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewGroup {
    pub start_row: u32,
    pub end_row_exclusive: u32,
    pub hunk_indices: Vec<usize>,
}

/// Groups sorted `spans` (top to bottom) whose gap is at most
/// `MAX_UNCHANGED_LINES_INSIDE_CHANGE` unchanged lines.
pub fn group_close_hunks(spans: &[HunkSpan]) -> Vec<ReviewGroup> {
    let mut groups: Vec<ReviewGroup> = Vec::new();
    let mut prev_end: Option<u32> = None;

    for span in spans {
        let should_merge = match (groups.last(), prev_end) {
            (Some(_), Some(last_end)) => {
                span.start_row.saturating_sub(last_end) <= MAX_UNCHANGED_LINES_INSIDE_CHANGE
            }
            _ => false,
        };

        if should_merge && let Some(group) = groups.last_mut() {
            group.end_row_exclusive = group.end_row_exclusive.max(span.end_row_exclusive);
            group.hunk_indices.push(span.hunk_index);
        } else {
            groups.push(ReviewGroup {
                start_row: span.start_row,
                end_row_exclusive: span.end_row_exclusive,
                hunk_indices: vec![span.hunk_index],
            });
        }

        prev_end = Some(
            prev_end
                .map(|e| e.max(span.end_row_exclusive))
                .unwrap_or(span.end_row_exclusive),
        );
    }

    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_hunks_separated_by_up_to_ten_unchanged_lines() {
        let spans = [
            HunkSpan {
                start_row: 2,
                end_row_exclusive: 5,
                hunk_index: 0,
            },
            // Exactly 10 unchanged lines between 5 and 15 -> merged
            HunkSpan {
                start_row: 15,
                end_row_exclusive: 17,
                hunk_index: 1,
            },
            // 11 unchanged lines between 17 and 28 -> separate group
            HunkSpan {
                start_row: 28,
                end_row_exclusive: 30,
                hunk_index: 2,
            },
        ];

        let groups = group_close_hunks(&spans);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].start_row, 2);
        assert_eq!(groups[0].end_row_exclusive, 17);
        assert_eq!(groups[0].hunk_indices, vec![0, 1]);
        assert_eq!(groups[1].start_row, 28);
        assert_eq!(groups[1].end_row_exclusive, 30);
        assert_eq!(groups[1].hunk_indices, vec![2]);
    }

    #[test]
    fn empty_input_returns_empty_groups() {
        assert!(group_close_hunks(&[]).is_empty());
    }
}
