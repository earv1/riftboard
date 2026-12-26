//! `tui.toml` saved-view config and filter/search/sort/group engine
//! (`docs/tui-design.md` §4, parity with `cli/query.ts` and `src/boardSearch.ts`).
//!
//! Pure, sans-I/O, wasm32-safe.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::seen::parse_iso_ms;

/// Top-level `~/.config/riftboard/tui.toml` configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TuiConfig {
    /// View `id` selected on startup. Defaults to `"board"`.
    #[serde(default = "default_view_id")]
    pub default_view: String,
    /// When `true`, prompt `[y/N]` before posting a 1-key decision answer.
    #[serde(default)]
    pub confirm_decision: bool,
    /// Saved views (`[[view]]`). When omitted, [`builtin_views`] are loaded.
    #[serde(default = "builtin_views", rename = "view")]
    pub views: Vec<ViewConfig>,
}

fn default_view_id() -> String {
    "board".to_string()
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            default_view: default_view_id(),
            confirm_decision: false,
            views: builtin_views(),
        }
    }
}

impl TuiConfig {
    /// Parse `tui.toml`. If `[[view]]` is omitted, [`builtin_views`] are used.
    pub fn from_toml_str(raw: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(raw)
    }

    /// Resolve the startup view index (`default_view`), falling back to `0`.
    pub fn default_view_index(&self) -> usize {
        self.views
            .iter()
            .position(|v| v.id == self.default_view)
            .unwrap_or(0)
    }
}

/// Renderer mode for a saved view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewKind {
    #[default]
    List,
    Decisions,
    Board,
}

/// Card sort key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortBy {
    #[default]
    Board,
    Position,
    Updated,
    Title,
}

/// Card grouping mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    #[default]
    None,
    Column,
    Board,
}

/// A single `[[view]]` definition from `tui.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: ViewKind,
    #[serde(default)]
    pub boards: Vec<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub exclude_columns: Vec<String>,
    /// Card must have **all** of these tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Card must have **at least one** of these tags (for `ViewKind::Decisions`, cards with an
    /// open `## Decision` block also satisfy this clause).
    #[serde(default)]
    pub any_tags: Vec<String>,
    /// Card must have **none** of these tags.
    #[serde(default)]
    pub no_tags: Vec<String>,
    /// Card's assignee must match one of these exact names (unassigned cards never match).
    #[serde(default)]
    pub assignee: Vec<String>,
    /// `Some(false)` = open only, `Some(true)` = done only, `None` = either.
    #[serde(default)]
    pub done: Option<bool>,
    /// `Some(true)` = requires an open `## Decision` block, `Some(false)` = excludes them.
    #[serde(default)]
    pub has_decision: Option<bool>,
    #[serde(default)]
    pub sort: SortBy,
    #[serde(default)]
    pub desc: bool,
    #[serde(default)]
    pub group_by: GroupBy,
}

/// Built-in default views (`Board` only) loaded when `tui.toml` is absent.
pub fn builtin_views() -> Vec<ViewConfig> {
    vec![ViewConfig {
        id: "board".into(),
        name: "Board".into(),
        kind: ViewKind::Board,
        sort: SortBy::Board,
        desc: false,
        group_by: GroupBy::Column,
        ..Default::default()
    }]
}

/// Card projection used by the view filter, search, sort, and grouping engine.
#[derive(Debug, Clone, PartialEq)]
pub struct CardViewItem {
    pub board: String,
    pub id: String,
    pub title: String,
    pub description: String,
    pub column: String,
    pub position: f64,
    pub done: bool,
    pub archived: bool,
    pub tags: Vec<String>,
    pub assignee: Option<String>,
    pub updated: Option<String>,
    pub has_open_decision: bool,
}

/// Whether `card` needs the owner's attention: open (`!done`, `!archived`) and any of:
/// - has an open linked decision
/// - sits in the `Needs Decision` or `Review` column (case-insensitive)
/// - carries `#for-owner` or any `#owner-*` tag (`#owner-decision`, `#owner-grooms`, …)
/// - is assigned to `earv1` or `owner` (case-insensitive)
pub fn card_needs_me(card: &CardViewItem) -> bool {
    if card.done || card.archived {
        return false;
    }
    if card.has_open_decision
        || card.column.eq_ignore_ascii_case("review")
        || crate::decisions::is_needs_decision_column(&card.column)
    {
        return true;
    }
    if card.tags.iter().any(|t| {
        t.eq_ignore_ascii_case("for-owner")
            || (t.len() > "owner-".len()
                && t.get(.."owner-".len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("owner-")))
    }) {
        return true;
    }
    card.assignee.as_deref().is_some_and(|a| {
        let trimmed = a.trim();
        trimmed.eq_ignore_ascii_case("earv1") || trimmed.eq_ignore_ascii_case("owner")
    })
}

/// Live incremental search matcher (parity with `matchesBoardSearch` in `src/boardSearch.ts`).
///
/// Splits `query` on whitespace into case-insensitive terms; every term must match in at least
/// one field (`title`, `description`, or `#<tag>`). Terms never span across two fields.
pub fn matches_search(card: &CardViewItem, query: &str) -> bool {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();
    if terms.is_empty() {
        return true;
    }
    let title = card.title.to_lowercase();
    let desc = card.description.to_lowercase();
    let tags: Vec<String> = card
        .tags
        .iter()
        .map(|t| format!("#{}", t.to_ascii_lowercase()))
        .collect();

    terms.iter().all(|term| {
        title.contains(term.as_str())
            || desc.contains(term.as_str())
            || tags.iter().any(|t| t.contains(term.as_str()))
    })
}

/// Whether `card` passes all filter predicates of `view` (combined with AND).
pub fn matches_view(card: &CardViewItem, view: &ViewConfig) -> bool {
    if !view.boards.is_empty() && !view.boards.iter().any(|b| b == &card.board) {
        return false;
    }
    if !view.columns.is_empty() && !column_matches(&card.column, &view.columns) {
        return false;
    }
    if !view.exclude_columns.is_empty() && column_matches(&card.column, &view.exclude_columns) {
        return false;
    }
    if !view.tags.iter().all(|t| card.tags.iter().any(|ct| ct == t)) {
        return false;
    }
    if !view.any_tags.is_empty() {
        let has_any_tag = view
            .any_tags
            .iter()
            .any(|t| card.tags.iter().any(|ct| ct == t));
        let decision_override = view.kind == ViewKind::Decisions && card.has_open_decision;
        if !has_any_tag && !decision_override {
            return false;
        }
    }
    if view
        .no_tags
        .iter()
        .any(|t| card.tags.iter().any(|ct| ct == t))
    {
        return false;
    }
    if !view.assignee.is_empty() {
        let Some(ref a) = card.assignee else {
            return false;
        };
        if !view.assignee.iter().any(|wanted| wanted == a) {
            return false;
        }
    }
    if let Some(done) = view.done {
        if card.done != done {
            return false;
        }
    }
    if let Some(has_dec) = view.has_decision {
        if card.has_open_decision != has_dec {
            return false;
        }
    }
    true
}

fn column_matches(card_col: &str, list: &[String]) -> bool {
    // Exact match first, case-insensitive fallback (docs/tui-design.md §4).
    list.iter()
        .any(|c| c == card_col || c.eq_ignore_ascii_case(card_col))
}

/// Filter `cards` by `view` predicates and optional `search_query`.
pub fn filter_cards<'a>(
    cards: &'a [CardViewItem],
    view: &ViewConfig,
    search_query: &str,
) -> Vec<&'a CardViewItem> {
    cards
        .iter()
        .filter(|c| matches_view(c, view) && matches_search(c, search_query))
        .collect()
}

/// Sort filtered card references in place.
///
/// - `SortBy::Board`: `board`, then column index in `column_order` (unknown last), then `position`,
///   then `id` (reversed if `desc`).
/// - `SortBy::Position`: `position`, then `id` (reversed if `desc`).
/// - `SortBy::Updated`: newest-first (`desc`) or oldest-first (`!desc`), with cards missing
///   `updated` **always last** (parity with `cli/query.ts`), tie-breaking by `id` asc.
/// - `SortBy::Title`: case-insensitive `title`, tie-breaking by `id` asc (reversed if `desc`).
pub fn sort_cards(
    cards: &mut [&CardViewItem],
    sort: SortBy,
    desc: bool,
    column_order: &BTreeMap<String, Vec<String>>,
) {
    cards.sort_by(|a, b| compare_cards(a, b, sort, desc, column_order));
}

fn compare_cards(
    a: &CardViewItem,
    b: &CardViewItem,
    sort: SortBy,
    desc: bool,
    column_order: &BTreeMap<String, Vec<String>>,
) -> Ordering {
    match sort {
        SortBy::Board => {
            let ord = a
                .board
                .cmp(&b.board)
                .then_with(|| {
                    col_index(column_order, &a.board, &a.column)
                        .cmp(&col_index(column_order, &b.board, &b.column))
                })
                .then_with(|| a.position.total_cmp(&b.position))
                .then_with(|| a.id.cmp(&b.id));
            if desc { ord.reverse() } else { ord }
        }
        SortBy::Position => {
            let ord = a
                .position
                .total_cmp(&b.position)
                .then_with(|| a.id.cmp(&b.id));
            if desc { ord.reverse() } else { ord }
        }
        SortBy::Updated => {
            let a_ms = a.updated.as_deref().and_then(parse_iso_ms);
            let b_ms = b.updated.as_deref().and_then(parse_iso_ms);
            match (a_ms, b_ms) {
                (Some(am), Some(bm)) => {
                    let ord = if desc { bm.cmp(&am) } else { am.cmp(&bm) };
                    ord.then_with(|| a.id.cmp(&b.id))
                }
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => a.id.cmp(&b.id),
            }
        }
        SortBy::Title => {
            let ord = a
                .title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.id.cmp(&b.id));
            if desc { ord.reverse() } else { ord }
        }
    }
}

fn col_index(column_order: &BTreeMap<String, Vec<String>>, board: &str, col: &str) -> usize {
    column_order
        .get(board)
        .and_then(|cols| {
            cols.iter()
                .position(|c| c == col || c.eq_ignore_ascii_case(col))
        })
        .unwrap_or(usize::MAX)
}

/// A rendered group of cards (e.g. grouped by board or by column).
#[derive(Debug, Clone, PartialEq)]
pub struct CardGroup<'a> {
    pub key: String,
    pub cards: Vec<&'a CardViewItem>,
}

/// Group already-sorted cards according to `group_by`.
///
/// Preserves the order of cards within each group and the first-seen order of group keys.
pub fn group_cards<'a>(
    cards: Vec<&'a CardViewItem>,
    group_by: GroupBy,
) -> Vec<CardGroup<'a>> {
    if cards.is_empty() {
        return Vec::new();
    }
    match group_by {
        GroupBy::None => vec![CardGroup {
            key: String::new(),
            cards,
        }],
        GroupBy::Board | GroupBy::Column => {
            let mut groups: Vec<CardGroup<'a>> = Vec::new();
            for card in cards {
                let key = match group_by {
                    GroupBy::Board => card.board.as_str(),
                    GroupBy::Column => card.column.as_str(),
                    GroupBy::None => "",
                };
                if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
                    g.cards.push(card);
                } else {
                    groups.push(CardGroup {
                        key: key.to_string(),
                        cards: vec![card],
                    });
                }
            }
            groups
        }
    }
}

/// Run the full view pipeline: filter -> search -> sort -> group.
pub fn apply_view<'a>(
    cards: &'a [CardViewItem],
    view: &ViewConfig,
    search_query: &str,
    column_order: &BTreeMap<String, Vec<String>>,
) -> Vec<CardGroup<'a>> {
    let mut filtered = filter_cards(cards, view, search_query);
    sort_cards(&mut filtered, view.sort, view.desc, column_order);
    group_cards(filtered, view.group_by)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cards() -> Vec<CardViewItem> {
        vec![
            CardViewItem {
                board: "alpha".into(),
                id: "a1".into(),
                title: "Alpha One".into(),
                description: "The session cookie expires early.".into(),
                column: "Todo".into(),
                position: 0.0,
                done: false,
                archived: false,
                tags: vec!["bug".into(), "p1".into()],
                assignee: None,
                updated: Some("2024-01-02T00:00:00.000Z".into()),
                has_open_decision: false,
            },
            CardViewItem {
                board: "alpha".into(),
                id: "a2".into(),
                title: "Alpha Two".into(),
                description: "".into(),
                column: "Todo".into(),
                position: 1.0,
                done: false,
                archived: false,
                tags: vec![],
                assignee: Some("unseen".into()),
                updated: None,
                has_open_decision: true,
            },
            CardViewItem {
                board: "beta".into(),
                id: "b1".into(),
                title: "Beta One".into(),
                description: "".into(),
                column: "Doing".into(),
                position: 0.0,
                done: true,
                archived: false,
                tags: vec!["bug".into()],
                assignee: Some("everyone".into()),
                updated: Some("2024-01-01T00:00:00.000Z".into()),
                has_open_decision: false,
            },
            CardViewItem {
                board: "beta".into(),
                id: "b2".into(),
                title: "Beta Two".into(),
                description: "".into(),
                column: "Backlog".into(),
                position: 0.0,
                done: false,
                archived: false,
                tags: vec!["owner-decision".into()],
                assignee: Some("pi riftpipe 2".into()),
                updated: Some("2024-01-03T00:00:00.000Z".into()),
                has_open_decision: false,
            },
            CardViewItem {
                board: "gamma".into(),
                id: "g1".into(),
                title: "Gamma One".into(),
                description: "".into(),
                column: "Todo".into(),
                position: 0.0,
                done: false,
                archived: false,
                tags: vec!["ungroomed".into()],
                assignee: None,
                updated: None,
                has_open_decision: false,
            },
        ]
    }

    fn sample_col_order() -> BTreeMap<String, Vec<String>> {
        BTreeMap::from([
            ("alpha".into(), vec!["Todo".into(), "Doing".into()]),
            ("beta".into(), vec!["Backlog".into(), "Doing".into()]),
            ("gamma".into(), vec!["Todo".into()]),
        ])
    }

    #[test]
    fn default_config_and_toml_parse() {
        let cfg = TuiConfig::default();
        let names: Vec<&str> = cfg.views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, vec!["Board"]);
        assert_eq!(cfg.default_view_index(), 0);
        assert!(!cfg.confirm_decision);

        let parsed = TuiConfig::from_toml_str("confirm_decision = true\n").unwrap();
        assert!(parsed.confirm_decision);
        assert_eq!(parsed.views.len(), 1);
        assert_eq!(parsed.default_view, "board");

        let custom = r#"
default_view = "todo"
confirm_decision = true

[[view]]
id = "todo"
name = "Todo"
boards = ["riftpipe"]
columns = ["Todo", "Doing"]
no_tags = ["ungroomed"]
assignee = ["owner", "everyone"]
sort = "board"
group_by = "column"
"#;
        let parsed = TuiConfig::from_toml_str(custom).unwrap();
        assert_eq!(parsed.default_view, "todo");
        assert_eq!(parsed.default_view_index(), 0);
        assert_eq!(parsed.views.len(), 1);
        assert_eq!(parsed.views[0].boards, vec!["riftpipe"]);
        assert_eq!(parsed.views[0].group_by, GroupBy::Column);
    }

    #[test]
    fn matches_search_parity_with_board_search_ts() {
        let cards = sample_cards();
        assert!(matches_search(&cards[0], ""));
        assert!(matches_search(&cards[0], "   "));
        assert!(matches_search(&cards[0], "alpha"));
        assert!(matches_search(&cards[0], "COOKIE"));
        assert!(matches_search(&cards[0], "p1"));
        assert!(matches_search(&cards[0], "#p1"));
        assert!(matches_search(&cards[0], "alpha cookie #bug"));
        assert!(!matches_search(&cards[0], "alpha logout"));
        // Does not span across two fields.
        let c = CardViewItem {
            title: "ab".into(),
            description: "cd".into(),
            ..cards[0].clone()
        };
        assert!(!matches_search(&c, "bc"));
    }

    #[test]
    fn filter_cards_combines_predicates() {
        let cards = sample_cards();
        let v = ViewConfig {
            boards: vec!["alpha".into()],
            columns: vec!["todo".into()], // case-insensitive fallback
            no_tags: vec!["ungroomed".into()],
            done: Some(false),
            ..Default::default()
        };
        let ids: Vec<&str> = filter_cards(&cards, &v, "")
            .into_iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, vec!["a1", "a2"]);

        // Decisions view includes both #owner-decision and cards with an open ## Decision block.
        let dec = ViewConfig {
            id: "decisions".into(),
            name: "Dec".into(),
            kind: ViewKind::Decisions,
            any_tags: vec!["owner-decision".into()],
            done: Some(false),
            ..Default::default()
        };
        let dec_ids: Vec<&str> = filter_cards(&cards, &dec, "")
            .into_iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(dec_ids, vec!["a2", "b2"]);

        // Exact assignee matching.
        let by_assignee = ViewConfig {
            assignee: vec!["unseen".into()],
            ..Default::default()
        };
        assert_eq!(
            filter_cards(&cards, &by_assignee, "")
                .into_iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a2"]
        );
        let wrong_case = ViewConfig {
            assignee: vec!["Unseen".into()],
            ..Default::default()
        };
        assert!(filter_cards(&cards, &wrong_case, "").is_empty());
    }

    #[test]
    fn sort_cards_board_and_updated_order() {
        let cards = sample_cards();
        let col_order = sample_col_order();

        let mut refs: Vec<&CardViewItem> = cards.iter().collect();
        sort_cards(&mut refs, SortBy::Board, false, &col_order);
        assert_eq!(
            refs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["a1", "a2", "b2", "b1", "g1"]
        );

        sort_cards(&mut refs, SortBy::Updated, true, &col_order);
        assert_eq!(
            refs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["b2", "a1", "b1", "a2", "g1"]
        );

        sort_cards(&mut refs, SortBy::Updated, false, &col_order);
        assert_eq!(
            refs.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            vec!["b1", "a1", "b2", "a2", "g1"]
        );
    }

    #[test]
    fn apply_view_groups_correctly() {
        let cards = sample_cards();
        let col_order = sample_col_order();
        let v = ViewConfig {
            done: Some(false),
            sort: SortBy::Board,
            group_by: GroupBy::Board,
            ..Default::default()
        };
        let groups = apply_view(&cards, &v, "", &col_order);
        let keys: Vec<&str> = groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, vec!["alpha", "beta", "gamma"]);
        assert_eq!(groups[0].cards.len(), 2);
        assert_eq!(groups[1].cards.len(), 1);
        assert_eq!(groups[2].cards.len(), 1);
    }

    #[test]
    fn card_needs_me_matches_open_tags_and_decisions() {
        let base = CardViewItem {
            board: "alpha".into(),
            id: "c1".into(),
            title: "Base".into(),
            description: String::new(),
            column: "Todo".into(),
            position: 0.0,
            done: false,
            archived: false,
            tags: vec![],
            assignee: None,
            updated: None,
            has_open_decision: false,
        };
        assert!(!card_needs_me(&base));

        let for_owner = CardViewItem {
            tags: vec!["for-owner".into()],
            ..base.clone()
        };
        assert!(card_needs_me(&for_owner));

        let owner_dec = CardViewItem {
            tags: vec!["owner-decision".into()],
            ..base.clone()
        };
        assert!(card_needs_me(&owner_dec));

        let owner_grooms = CardViewItem {
            tags: vec!["owner-grooms".into()],
            ..base.clone()
        };
        assert!(card_needs_me(&owner_grooms));

        let owner_upper = CardViewItem {
            tags: vec!["OWNER-REVIEW".into()],
            ..base.clone()
        };
        assert!(card_needs_me(&owner_upper));

        let bare_owner_prefix = CardViewItem {
            tags: vec!["owner-".into(), "🚀owner-test".into()],
            ..base.clone()
        };
        assert!(!card_needs_me(&bare_owner_prefix));

        let in_review = CardViewItem {
            column: "Review".into(),
            ..base.clone()
        };
        assert!(card_needs_me(&in_review));

        let in_review_lower = CardViewItem {
            column: "review".into(),
            ..base.clone()
        };
        assert!(card_needs_me(&in_review_lower));

        let assigned_earv1 = CardViewItem {
            assignee: Some("earv1".into()),
            ..base.clone()
        };
        assert!(card_needs_me(&assigned_earv1));

        let assigned_owner = CardViewItem {
            assignee: Some(" Owner ".into()),
            ..base.clone()
        };
        assert!(card_needs_me(&assigned_owner));

        let assigned_agent = CardViewItem {
            assignee: Some("pi-riftpipe".into()),
            ..base.clone()
        };
        assert!(!card_needs_me(&assigned_agent));

        let open_dec = CardViewItem {
            has_open_decision: true,
            ..base.clone()
        };
        assert!(card_needs_me(&open_dec));

        let in_needs_decision = CardViewItem {
            column: "Needs Decision".into(),
            ..base.clone()
        };
        assert!(card_needs_me(&in_needs_decision));

        let in_needs_decision_lower = CardViewItem {
            column: "needs decision".into(),
            ..base.clone()
        };
        assert!(card_needs_me(&in_needs_decision_lower));

        let done_for_owner = CardViewItem {
            done: true,
            column: "Review".into(),
            tags: vec!["for-owner".into(), "owner-grooms".into()],
            assignee: Some("earv1".into()),
            has_open_decision: true,
            ..base.clone()
        };
        assert!(!card_needs_me(&done_for_owner));

        let archived_for_owner = CardViewItem {
            archived: true,
            column: "Review".into(),
            tags: vec!["for-owner".into(), "owner-grooms".into()],
            assignee: Some("owner".into()),
            has_open_decision: true,
            ..base.clone()
        };
        assert!(!card_needs_me(&archived_for_owner));
    }
}
