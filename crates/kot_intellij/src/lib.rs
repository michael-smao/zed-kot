//! IntelliJ-style navigation and workflow chrome for zed-kot (SPEC-02).
//!
//! Provides unified Search Everywhere (`⇧⇧`), Go to Class (`⌘O`), Go to Symbol
//! (`⌥⌘O`, including `Class.member` / `Class#method` qualified lookup), and
//! Text search in a single 6-tab GPUI modal with live code previews.

pub mod query;
mod search_everywhere;

use gpui::{App, Context, Window, actions};
use workspace::Workspace;

pub use query::{QualifiedSymbolQuery, SearchTab, humanize_action_name, is_class_symbol_kind};
pub use search_everywhere::SearchEverywhereModal;

actions!(
    kot_intellij,
    [
        /// Opens IntelliJ-style Search Everywhere (`All` tab), or cycles tabs when already open.
        SearchEverywhere,
        /// Opens Search Everywhere on the `Classes` tab (`⌘O`).
        GoToClass,
        /// Opens Search Everywhere on the `Symbols` tab (`⌥⌘O`).
        GoToSymbol,
        /// Opens Search Everywhere on the `Files` tab.
        GoToFile,
        /// Opens Search Everywhere on the `Actions` tab.
        GoToAction,
        /// Opens Search Everywhere on the `Text` tab.
        FindText,
        /// Switches to the next tab inside Search Everywhere (`Tab`).
        NextTab,
        /// Switches to the previous tab inside Search Everywhere (`⇧Tab`).
        PrevTab,
        /// Contextual F7: steps into when a debug session is active, otherwise jumps to next change.
        StepIntoOrNextChange,
        /// Contextual Shift+F7: jumps to previous change when not debugging.
        PreviousChange,
    ]
);

pub fn init(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, _window: Option<&mut Window>, _cx: &mut Context<Workspace>| {
            workspace
                .register_action(|workspace, _: &SearchEverywhere, window, cx| {
                    SearchEverywhereModal::toggle_or_cycle(workspace, SearchTab::All, true, window, cx);
                })
                .register_action(|workspace, _: &GoToClass, window, cx| {
                    SearchEverywhereModal::toggle_or_cycle(workspace, SearchTab::Classes, false, window, cx);
                })
                .register_action(|workspace, _: &GoToSymbol, window, cx| {
                    SearchEverywhereModal::toggle_or_cycle(workspace, SearchTab::Symbols, false, window, cx);
                })
                .register_action(|workspace, _: &GoToFile, window, cx| {
                    SearchEverywhereModal::toggle_or_cycle(workspace, SearchTab::Files, false, window, cx);
                })
                .register_action(|workspace, _: &GoToAction, window, cx| {
                    SearchEverywhereModal::toggle_or_cycle(workspace, SearchTab::Actions, false, window, cx);
                })
                .register_action(|workspace, _: &FindText, window, cx| {
                    SearchEverywhereModal::toggle_or_cycle(workspace, SearchTab::Text, false, window, cx);
                })
                .register_action(|workspace, _: &StepIntoOrNextChange, window, cx| {
                    let has_debug_session = workspace
                        .panel::<debugger_ui::debugger_panel::DebugPanel>(cx)
                        .and_then(|panel| panel.read(cx).active_session())
                        .is_some();
                    if has_debug_session {
                        window.dispatch_action(Box::new(debugger_ui::StepInto), cx);
                    } else {
                        window.dispatch_action(Box::new(kot_change_review::NextChange), cx);
                    }
                })
                .register_action(|_workspace, _: &PreviousChange, window, cx| {
                    window.dispatch_action(Box::new(kot_change_review::PreviousChange), cx);
                });
        },
    )
    .detach();
}

#[cfg(test)]
mod tests {
    use settings::KeymapFile;
    use theme_settings::ThemeFamilyContent;

    #[test]
    fn intellij_islands_theme_bundle_is_valid_and_complete() {
        let json = include_str!("../../../assets/themes/intellij_islands/intellij_islands.json");
        let family: ThemeFamilyContent =
            serde_json::from_str(json).expect("intellij_islands.json must deserialize cleanly");
        let names: Vec<&str> = family.themes.iter().map(|t| t.name.as_str()).collect();
        assert!(
            names.contains(&"IntelliJ Islands Dark"),
            "missing IntelliJ Islands Dark in {names:?}"
        );
        assert!(
            names.contains(&"IntelliJ Islands Light"),
            "missing IntelliJ Islands Light in {names:?}"
        );
    }

    #[test]
    fn macos_jetbrains_keymap_parses_and_contains_kot_bindings() {
        let json = include_str!("../../../assets/keymaps/macos/jetbrains.json");
        let keymap = KeymapFile::parse(json).expect("macos jetbrains.json must parse cleanly");
        assert!(
            keymap.sections().next().is_some(),
            "jetbrains keymap must contain sections"
        );
        for required in [
            "kot_intellij::SearchEverywhere",
            "kot_intellij::GoToClass",
            "kot_intellij::GoToSymbol",
            "kot_intellij::NextTab",
            "kot_intellij::PrevTab",
            "kot_intellij::StepIntoOrNextChange",
            "kot_intellij::PreviousChange",
            "git_graph::Open",
            "outline::Toggle",
        ] {
            assert!(
                json.contains(required),
                "expected keymap binding for {required}"
            );
        }
    }
}
