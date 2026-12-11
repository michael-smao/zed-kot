//! Pure query parsing, tab state, and symbol classification helpers for
//! Search Everywhere, Go to Class (`⌘O`), and Go to Symbol (`⌥⌘O`).

use language::SymbolKind;
use ui::Color;

/// Tabs shown at the top of the IntelliJ-style Search Everywhere modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchTab {
    All,
    Classes,
    Files,
    Symbols,
    Actions,
    Text,
}

impl SearchTab {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Classes,
        Self::Files,
        Self::Symbols,
        Self::Actions,
        Self::Text,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Classes => "Classes",
            Self::Files => "Files",
            Self::Symbols => "Symbols",
            Self::Actions => "Actions",
            Self::Text => "Text",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Self::All => "Search Everywhere — classes, files, symbols, actions...",
            Self::Classes => "Go to Class — classes, structs, interfaces, enums, types...",
            Self::Files => "Go to File — search project files...",
            Self::Symbols => "Go to Symbol — methods, functions, fields (supports Class.member)...",
            Self::Actions => "Go to Action — run any IDE action...",
            Self::Text => "Search Text — find text across project files...",
        }
    }

    pub fn next(self) -> Self {
        let ix = Self::ALL
            .iter()
            .position(|tab| *tab == self)
            .unwrap_or(0);
        Self::ALL[(ix + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let ix = Self::ALL
            .iter()
            .position(|tab| *tab == self)
            .unwrap_or(0);
        Self::ALL[(ix + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Returns `true` for symbol kinds shown in IntelliJ's Go to Class (`⌘O`).
pub fn is_class_symbol_kind(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class
            | SymbolKind::Struct
            | SymbolKind::Interface
            | SymbolKind::Enum
            | SymbolKind::TypeParameter
            | SymbolKind::Namespace
            | SymbolKind::Module
    )
}

/// Compact single-letter IntelliJ-style gutter badge and accent color for a symbol kind.
pub fn symbol_kind_badge(kind: SymbolKind) -> (&'static str, Color) {
    match kind {
        SymbolKind::Class => ("C", Color::Accent),
        SymbolKind::Interface => ("I", Color::Success),
        SymbolKind::Struct => ("S", Color::Accent),
        SymbolKind::Enum => ("E", Color::Warning),
        SymbolKind::Module | SymbolKind::Namespace | SymbolKind::Package => ("M", Color::Muted),
        SymbolKind::Method | SymbolKind::Constructor => ("m", Color::Info),
        SymbolKind::Function => ("f", Color::Info),
        SymbolKind::Property | SymbolKind::Field => ("p", Color::Hint),
        SymbolKind::Constant | SymbolKind::EnumMember => ("K", Color::Warning),
        SymbolKind::TypeParameter => ("T", Color::Accent),
        _ => ("v", Color::Muted),
    }
}

/// Parsed symbol query supporting IntelliJ's qualified member syntax:
/// - `UserService.create` -> container `"UserService"`, member `"create"`
/// - `AuthController#login` -> container `"AuthController"`, member `"login"`
/// - `crate::foo::Bar` -> container `"crate::foo"`, member `"Bar"`
/// - `UserService` -> container `None`, member `"UserService"`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifiedSymbolQuery {
    pub container: Option<String>,
    pub member: String,
    pub lsp_query: String,
}

impl QualifiedSymbolQuery {
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        for sep in ['#', '.'] {
            if let Some((left, right)) = trimmed.rsplit_once(sep) {
                let left = left.trim();
                let right = right.trim();
                if !left.is_empty() {
                    let lsp_query = if right.is_empty() { left } else { right };
                    return Self {
                        container: Some(left.to_string()),
                        member: right.to_string(),
                        lsp_query: lsp_query.to_string(),
                    };
                }
            }
        }
        if let Some((left, right)) = trimmed.rsplit_once("::") {
            let left = left.trim();
            let right = right.trim();
            if !left.is_empty() {
                let lsp_query = if right.is_empty() { left } else { right };
                return Self {
                    container: Some(left.to_string()),
                    member: right.to_string(),
                    lsp_query: lsp_query.to_string(),
                };
            }
        }

        Self {
            container: None,
            member: trimmed.to_string(),
            lsp_query: trimmed.to_string(),
        }
    }

    /// Checks whether a symbol's container name or relative path satisfies the
    /// optional container qualifier (case-insensitive subsequence or substring).
    pub fn matches_container(&self, container_name: Option<&str>, path_hint: &str) -> bool {
        let Some(needle) = self.container.as_deref() else {
            return true;
        };
        if container_name.is_some_and(|c| fuzzy_contains_ignore_case(c, needle)) {
            return true;
        }
        fuzzy_contains_ignore_case(path_hint, needle)
    }
}

/// Returns `true` if all characters of `needle` appear in `haystack` in order
/// (case-insensitive), matching both exact substrings and IntelliJ camelHumps
/// like `US` -> `UserService`.
pub fn fuzzy_contains_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let mut needle_chars = needle.chars().flat_map(|c| c.to_lowercase());
    let Some(mut target) = needle_chars.next() else {
        return true;
    };
    for h in haystack.chars().flat_map(|c| c.to_lowercase()) {
        if h == target {
            match needle_chars.next() {
                Some(next) => target = next,
                None => return true,
            }
        }
    }
    false
}

/// Converts Zed action IDs (e.g. `kot_intellij::GoToClass`) into readable
/// command-palette text (`kot intellij: go to class`).
pub fn humanize_action_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    let mut chars = name.chars().peekable();
    let mut prev_was_lower = false;

    while let Some(ch) = chars.next() {
        if ch == ':' && chars.peek() == Some(&':') {
            chars.next();
            out.push_str(": ");
            prev_was_lower = false;
        } else if ch == '_' {
            out.push(' ');
            prev_was_lower = false;
        } else if ch.is_uppercase() {
            if prev_was_lower {
                out.push(' ');
            }
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_was_lower = false;
        } else {
            out.push(ch);
            prev_was_lower = ch.is_lowercase();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_cycling_wraps_around_all_six_tabs() {
        let mut tab = SearchTab::All;
        for expected in [
            SearchTab::Classes,
            SearchTab::Files,
            SearchTab::Symbols,
            SearchTab::Actions,
            SearchTab::Text,
            SearchTab::All,
        ] {
            tab = tab.next();
            assert_eq!(tab, expected);
        }
        assert_eq!(SearchTab::All.prev(), SearchTab::Text);
        assert_eq!(SearchTab::Classes.prev(), SearchTab::All);
    }

    #[test]
    fn class_filter_accepts_types_and_rejects_methods_or_locals() {
        assert!(is_class_symbol_kind(SymbolKind::Class));
        assert!(is_class_symbol_kind(SymbolKind::Struct));
        assert!(is_class_symbol_kind(SymbolKind::Interface));
        assert!(is_class_symbol_kind(SymbolKind::Enum));
        assert!(is_class_symbol_kind(SymbolKind::Module));

        assert!(!is_class_symbol_kind(SymbolKind::Method));
        assert!(!is_class_symbol_kind(SymbolKind::Function));
        assert!(!is_class_symbol_kind(SymbolKind::Field));
        assert!(!is_class_symbol_kind(SymbolKind::Variable));
    }

    #[test]
    fn qualified_symbol_query_parses_dot_hash_and_colon_syntax() {
        let dot = QualifiedSymbolQuery::parse("UserService.create");
        assert_eq!(dot.container.as_deref(), Some("UserService"));
        assert_eq!(dot.member, "create");
        assert_eq!(dot.lsp_query, "create");
        assert!(dot.matches_container(Some("UserService"), "src/users.py"));
        assert!(dot.matches_container(None, "src/user_service.py"));
        assert!(!dot.matches_container(Some("OrderRepo"), "src/orders.py"));

        let hash = QualifiedSymbolQuery::parse("AuthCtrl#login");
        assert_eq!(hash.container.as_deref(), Some("AuthCtrl"));
        assert_eq!(hash.member, "login");
        assert!(hash.matches_container(Some("AuthController"), "auth.ts"));

        let trailing_dot = QualifiedSymbolQuery::parse("UserService.");
        assert_eq!(trailing_dot.container.as_deref(), Some("UserService"));
        assert_eq!(trailing_dot.member, "");
        assert_eq!(trailing_dot.lsp_query, "UserService");

        let plain = QualifiedSymbolQuery::parse("handleSubmit");
        assert_eq!(plain.container, None);
        assert_eq!(plain.member, "handleSubmit");
        assert!(plain.matches_container(None, "anything.ts"));
    }

    #[test]
    fn humanizes_zed_action_names() {
        assert_eq!(
            humanize_action_name("kot_intellij::GoToClass"),
            "kot intellij: go to class"
        );
        assert_eq!(
            humanize_action_name("git_panel::ToggleFocus"),
            "git panel: toggle focus"
        );
    }
}
