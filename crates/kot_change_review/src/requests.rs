//! Open change-request tracking and clipboard prompt formatting (SPEC-03 REQ-03.2).

/// One change request recorded by the reviewer for the external coding agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequest {
    pub id: u64,
    pub file_path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub passage: String,
    pub note: String,
}

impl ChangeRequest {
    /// Formats a single request cleanly for pasting into Claude Code.
    pub fn format_for_agent(&self) -> String {
        let range = if self.start_line == self.end_line {
            format!("line {}", self.start_line)
        } else {
            format!("lines {}-{}", self.start_line, self.end_line)
        };
        format!(
            "Please update `{}` ({}):\n\n```\n{}\n```\n\nRequested change: {}",
            self.file_path,
            range,
            self.passage.trim_end(),
            self.note.trim()
        )
    }
}

/// Ordered store of open change requests for a workspace.
#[derive(Debug, Default, Clone)]
pub struct RequestStore {
    next_id: u64,
    requests: Vec<ChangeRequest>,
}

impl RequestStore {
    pub fn add(
        &mut self,
        file_path: String,
        start_line: u32,
        end_line: u32,
        passage: String,
        note: String,
    ) -> ChangeRequest {
        self.next_id += 1;
        let req = ChangeRequest {
            id: self.next_id,
            file_path,
            start_line,
            end_line,
            passage,
            note,
        };
        self.requests.push(req.clone());
        req
    }

    pub fn undo_last(&mut self) -> Option<ChangeRequest> {
        self.requests.pop()
    }

    pub fn clear(&mut self) {
        self.requests.clear();
    }

    pub fn len(&self) -> usize {
        self.requests.len()
    }

    pub fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    pub fn all(&self) -> &[ChangeRequest] {
        &self.requests
    }

    /// Formats all open change requests as a single numbered prompt for the agent.
    pub fn format_all_for_agent(&self) -> Option<String> {
        if self.requests.is_empty() {
            return None;
        }
        let mut parts = Vec::with_capacity(self.requests.len());
        for (ix, req) in self.requests.iter().enumerate() {
            parts.push(format!("{}. {}", ix + 1, req.format_for_agent()));
        }
        Some(parts.join("\n\n---\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_formats_and_undoes_change_requests() {
        let mut store = RequestStore::default();
        assert!(store.format_all_for_agent().is_none());

        let r1 = store.add(
            "src/auth.py".into(),
            12,
            18,
            "def login():\n    pass".into(),
            "Return 401 on expired tokens".into(),
        );
        assert!(r1.format_for_agent().contains("`src/auth.py` (lines 12-18)"));
        assert!(r1.format_for_agent().contains("Return 401 on expired tokens"));

        let _r2 = store.add(
            "src/api.ts".into(),
            42,
            42,
            "const timeout = 0;".into(),
            "Use 30s timeout".into(),
        );
        let combined = store.format_all_for_agent().unwrap();
        assert!(combined.contains("1. Please update `src/auth.py`"));
        assert!(combined.contains("2. Please update `src/api.ts` (line 42)"));

        assert_eq!(store.undo_last().unwrap().id, 2);
        assert_eq!(store.len(), 1);
    }
}
