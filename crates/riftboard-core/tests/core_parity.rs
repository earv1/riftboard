use std::collections::{BTreeMap, BTreeSet};

use riftboard_core::assignee::{assignee_choices, clean_assignee, EVERYONE, MAX_ASSIGNEE_LEN};
use riftboard_core::board_format::{
    append_section, board_md, board_md_with_repo, card_from_files, card_md, clean_board_name,
    comment_filename, done_column, is_done_column, is_valid_repo, live_card_from_files,
    parse_board_md, parse_board_name, parse_comment, parse_meta, patch_row_text, render_board_name,
    row_problem, row_problem_text, sanitize_author, sanitize_file_name, split_card_md,
    tickets_table_spec, topic_fingerprint, RowFieldValue, RowProblem, StructuralPatch,
    UNKNOWN_COLUMN,
};
use riftboard_core::decisions::{
    card_has_open_decision, comment_answers_decision, format_decision_option, format_decision_text,
    has_fallback_decision, open_decisions, parse_decisions, resolves_last_open_decision,
};
use riftboard_core::reload::{
    changed_card_ids, is_ignored_watch_path, plan_reload, ReloadPlan,
};
use riftboard_core::subtasks::{
    add_subtask, find_subtask, parse_subtasks, progress_label, set_subtask_done,
    set_subtask_done_matching, subtask_progress, toggle_subtask_at, Subtask, SubtaskProgress,
};
use riftboard_core::tags::{
    all_tags, clean_tags, is_valid_tag, matches_tag_filter, normalize_tag, tag_changes,
    tag_row_fields, tags_from_row,
};

// ---------------------------------------------------------------------------
// board_format
// ---------------------------------------------------------------------------

#[test]
fn board_md_parse_and_serialize_roundtrip() {
    let raw = "# Riftpipe\n\nrepo: earv1/riftpipe\n\n- Backlog\n- Todo\n- todo\n- Doing\n- Done\n";
    let parsed = parse_board_md(raw);
    assert_eq!(parsed.title, "Riftpipe");
    assert_eq!(parsed.repo.as_deref(), Some("earv1/riftpipe"));
    assert_eq!(parsed.columns, vec!["Backlog", "Todo", "Doing", "Done"]);
    assert_eq!(done_column(&parsed.columns), Some("Done"));
    assert!(is_done_column(&parsed.columns, "Done"));
    assert!(!is_done_column(&parsed.columns, "Todo"));

    let rendered = board_md_with_repo(&parsed.title, &parsed.columns, parsed.repo.as_deref());
    assert_eq!(parse_board_md(&rendered), parsed);
    assert_eq!(
        board_md("My Board", &["Todo", "Done"]),
        "# My Board\n\n- Todo\n- Done\n"
    );

    assert!(is_valid_repo("earv1/riftboard"));
    assert!(!is_valid_repo("earv1/riftboard/extra"));
    assert!(!is_valid_repo("-bad/repo"));
}

#[test]
fn card_md_and_row_toml_roundtrip() {
    let text = "# Fix login\n\nDetails here.\n\n- [ ] step 1\n- [x] step 2\n";
    let (title, desc) = split_card_md(text);
    assert_eq!(title, "Fix login");
    assert_eq!(desc, "Details here.\n\n- [ ] step 1\n- [x] step 2");
    assert_eq!(card_md(&title, &desc), text);
    assert_eq!(card_md("Only Title", "   "), "# Only Title\n");
    assert_eq!(
        append_section("Base", "More", Some("Notes")),
        "Base\n\n## Notes\n\nMore"
    );

    let row = "column = \"Todo\"\ndone = false\nposition = 3\ntag-bug = true\n";
    let meta = parse_meta(row);
    assert_eq!(meta.column.as_deref(), Some("Todo"));
    assert_eq!(meta.position, 3);
    assert!(!meta.done);
    assert_eq!(meta.assignee, None);

    let patch = StructuralPatch {
        column: Some("Done".into()),
        position: Some(0),
        done: Some(true),
    };
    let mut changes = patch.to_changes();
    changes.insert("assignee".into(), Some(RowFieldValue::Str("owner".into())));
    changes.insert("tag-bug".into(), None);
    let patched = patch_row_text(row, &changes);
    assert_eq!(
        patched,
        "assignee = \"owner\"\ncolumn = \"Done\"\ndone = true\nposition = 0\n"
    );

    let cols = vec!["Todo".into(), "Doing".into(), "Done".into()];
    let card = card_from_files("tk_1", text, &patched, &cols);
    assert_eq!(card.id, "tk_1");
    assert_eq!(card.title, "Fix login");
    assert_eq!(card.column, "Done");
    assert!(card.done);
    assert_eq!(card.assignee.as_deref(), Some("owner"));
    assert_eq!(card.subtasks, SubtaskProgress { done: 1, total: 2 });

    let spec = tickets_table_spec();
    assert_eq!(spec.name, "tickets");
}

#[test]
fn live_card_row_problems() {
    let cols = vec!["Todo".into(), "Done".into()];
    assert_eq!(row_problem(None, &cols), Some(RowProblem::RowMissing));
    assert_eq!(
        row_problem(Some("column = \"Todo"), &cols),
        Some(RowProblem::RowUnreadable)
    );
    assert_eq!(
        row_problem(Some("position = 0\n"), &cols),
        Some(RowProblem::ColumnMissing)
    );
    assert_eq!(
        row_problem(Some("column = \"Ghost\"\n"), &cols),
        Some(RowProblem::ColumnUnknown {
            column: "Ghost".into()
        })
    );
    assert_eq!(
        row_problem_text(&RowProblem::ColumnUnknown {
            column: "Ghost".into()
        }),
        "column \u{201c}Ghost\u{201d} doesn't exist"
    );

    let broken = live_card_from_files("tk_x", "# Broken\n", None, &cols);
    assert_eq!(broken.column, UNKNOWN_COLUMN);
    assert!(!broken.done);
    assert_eq!(broken.row_problem, Some(RowProblem::RowMissing));
}

#[test]
fn comments_and_board_meta_helpers() {
    let fname = comment_filename("2026-12-20T12:34:56.789Z", "Worker Riftpipe");
    assert_eq!(fname, "2026-12-20T12-34-56.789Z__worker-riftpipe.md");
    let c = parse_comment(&fname, "Hello world\n").unwrap();
    assert_eq!(c.id, "2026-12-20T12-34-56.789Z__worker-riftpipe");
    assert_eq!(c.ts, "2026-12-20T12-34-56.789Z");
    assert_eq!(c.author, "worker-riftpipe");
    assert_eq!(c.text, "Hello world\n");

    assert_eq!(sanitize_author("   "), "anon");
    assert_eq!(sanitize_file_name("..my file?.png"), "my_file_.png");

    let clean = clean_board_name("  My   Board ").unwrap();
    assert_eq!(clean, "My Board");
    let toml_text = render_board_name(&clean);
    assert_eq!(parse_board_name(&toml_text).as_deref(), Some("My Board"));
    assert_eq!(topic_fingerprint(&[0xab; 32]).len(), 8);
}

// ---------------------------------------------------------------------------
// subtasks (parity with src/cardDetail/subtasks.test.ts)
// ---------------------------------------------------------------------------

const SUBTASK_DESC: &str = "\
Intro with a [ ] that isn't a task.

## Subtasks

- [ ] write the parser
- [x] render boxes
  - [X] nested, counted
* [ ] other bullet
1. [ ] ordered
> - [x] quoted

```
- [ ] in a fence: not a task
```

    - [ ] indented code: not a task

- [ ]
- [] no space
- plain item";

#[test]
fn subtasks_parse_progress_and_toggle() {
    assert_eq!(
        parse_subtasks(SUBTASK_DESC),
        vec![
            Subtask {
                line: 4,
                done: false,
                text: "write the parser".into()
            },
            Subtask {
                line: 5,
                done: true,
                text: "render boxes".into()
            },
            Subtask {
                line: 6,
                done: true,
                text: "nested, counted".into()
            },
            Subtask {
                line: 7,
                done: false,
                text: "other bullet".into()
            },
            Subtask {
                line: 8,
                done: false,
                text: "ordered".into()
            },
            Subtask {
                line: 9,
                done: true,
                text: "quoted".into()
            },
        ]
    );
    assert_eq!(parse_subtasks("no tasks here"), vec![]);
    assert_eq!(
        subtask_progress(SUBTASK_DESC),
        SubtaskProgress { done: 3, total: 6 }
    );
    assert_eq!(
        progress_label(SubtaskProgress { done: 3, total: 7 }),
        "3 of 7 subtasks done"
    );
    assert_eq!(
        progress_label(SubtaskProgress { done: 1, total: 1 }),
        "1 of 1 subtask done"
    );

    let ticked = set_subtask_done(SUBTASK_DESC, 0, true);
    assert_eq!(ticked.lines().nth(4), Some("- [x] write the parser"));
    assert_eq!(
        set_subtask_done(SUBTASK_DESC, 2, false).lines().nth(6),
        Some("  - [ ] nested, counted")
    );
    assert_eq!(
        set_subtask_done(SUBTASK_DESC, 5, false).lines().nth(9),
        Some("> - [ ] quoted")
    );
    assert_eq!(
        set_subtask_done(SUBTASK_DESC, 4, true).lines().nth(8),
        Some("1. [x] ordered")
    );
    assert_eq!(set_subtask_done(SUBTASK_DESC, 1, true), SUBTASK_DESC);
    assert_eq!(set_subtask_done(SUBTASK_DESC, 6, true), SUBTASK_DESC);
    assert_eq!(
        set_subtask_done("- [ ] keep [ ] this", 0, true),
        "- [x] keep [ ] this"
    );

    let toggled = toggle_subtask_at("- [ ] a\n- [x] b", 0);
    assert_eq!(toggled, "- [x] a\n- [x] b");
    assert_eq!(toggle_subtask_at(&toggled, 1), "- [x] a\n- [ ] b");
}

#[test]
fn subtasks_set_done_matching_and_add_and_eol() {
    let seen = "## Subtasks\n\n- [ ] one\n- [ ] two\n- [ ] three";
    let remote = "## Subtasks\n\n- [ ] zero\n- [ ] one\n- [ ] two\n- [ ] three (edited)";
    assert_eq!(
        set_subtask_done_matching(remote, seen, 1, true),
        "## Subtasks\n\n- [ ] zero\n- [ ] one\n- [x] two\n- [ ] three (edited)"
    );
    let twice = "- [ ] a\n- [ ] dup\n- [ ] b\n- [ ] dup";
    assert_eq!(
        set_subtask_done_matching(&format!("- [ ] new\n{twice}"), twice, 3, true),
        "- [ ] new\n- [ ] a\n- [ ] dup\n- [ ] b\n- [x] dup"
    );
    assert_eq!(
        set_subtask_done_matching(&format!("- [ ] new\n{twice}"), twice, 1, true),
        "- [ ] new\n- [ ] a\n- [x] dup\n- [ ] b\n- [ ] dup"
    );
    assert_eq!(
        set_subtask_done_matching(remote, &seen.replace("two", "gone"), 1, true),
        remote
    );

    assert_eq!(add_subtask("", "first").unwrap(), "## Subtasks\n\n- [ ] first");
    assert_eq!(
        add_subtask("Some text.\n", "first").unwrap(),
        "Some text.\n\n## Subtasks\n\n- [ ] first"
    );
    assert_eq!(
        add_subtask("## Subtasks\n\n- [ ] a\n- [x] b\n\n## Notes\n\nn", "c").unwrap(),
        "## Subtasks\n\n- [ ] a\n- [x] b\n- [ ] c\n\n## Notes\n\nn"
    );
    assert_eq!(
        add_subtask("## Subtasks\n1. [ ] a\n2. [ ] b", "c").unwrap(),
        "## Subtasks\n1. [ ] a\n2. [ ] b\n3. [ ] c"
    );
    assert!(add_subtask("", "   ").is_err());

    // CRLF and lone CR preservation.
    for eol in ["\r\n", "\r"] {
        let desc = ["Intro", "", "## Subtasks", "", "- [ ] one", "- [x] two", "", "## Notes", "", "n"].join(eol);
        assert_eq!(parse_subtasks(&desc).len(), 2);
        assert_eq!(
            set_subtask_done(&desc, 0, true),
            desc.replace("- [ ] one", "- [x] one")
        );
        assert_eq!(
            add_subtask(&desc, "three").unwrap(),
            desc.replace(&format!("- [x] two{eol}"), &format!("- [x] two{eol}- [ ] three{eol}"))
        );
    }

    let items = parse_subtasks("- [ ] write docs\n- [ ] write tests\n- [x] Ship");
    assert_eq!(find_subtask(&items, "2").unwrap(), 1);
    assert_eq!(find_subtask(&items, "ship").unwrap(), 2);
    assert_eq!(find_subtask(&items, "docs").unwrap(), 0);
    assert!(find_subtask(&items, "write").is_err());
    assert!(find_subtask(&items, "4").is_err());
}

// ---------------------------------------------------------------------------
// tags & assignee (parity with src/tags.test.ts and src/assignee.test.ts)
// ---------------------------------------------------------------------------

#[test]
fn tags_and_assignee_parity() {
    assert_eq!(normalize_tag("#Needs Review"), "needs-review");
    assert_eq!(normalize_tag("  BUG "), "bug");
    assert_eq!(normalize_tag("!!!"), "");
    assert!(is_valid_tag("p1"));
    assert!(!is_valid_tag("-x"));
    assert!(!is_valid_tag("a_b"));

    let row = "column = \"Todo\"\ntag-bug = true\ntag-ungroomed = true\ntag-off = false\ntag-Bad = true\n";
    assert_eq!(tags_from_row(row), vec!["bug", "ungroomed"]);
    assert_eq!(clean_tags(&["Bug", "bug", "#p1"]).unwrap(), vec!["bug", "p1"]);
    assert!(clean_tags(&["!!"]).is_err());
    assert_eq!(
        tag_row_fields(&["b", "a"]).unwrap(),
        BTreeMap::from([("tag-a".into(), true), ("tag-b".into(), true)])
    );

    let patch = tag_changes(
        &["ungroomed".into(), "bug".into()],
        &["p1", "bug"],
        &["ungroomed", "nope"],
    )
    .unwrap();
    assert_eq!(patch.added, vec!["p1"]);
    assert_eq!(patch.removed, vec!["ungroomed"]);
    assert_eq!(
        patch.changes,
        BTreeMap::from([
            ("tag-p1".into(), Some(true)),
            ("tag-ungroomed".into(), None),
        ])
    );
    assert!(tag_changes(&[], &["x"], &["x"]).is_err());

    assert!(matches_tag_filter(&["a".into()], ""));
    assert!(matches_tag_filter(&["a".into()], "a"));
    assert!(!matches_tag_filter(&["a".into()], "!a"));
    assert!(matches_tag_filter(&[], "!ungroomed"));
    assert_eq!(
        all_tags([&["b".to_string()][..], &["a".to_string(), "b".to_string()][..]]),
        vec!["a", "b"]
    );

    assert_eq!(clean_assignee("  unseen ").unwrap().as_deref(), Some("unseen"));
    assert_eq!(
        clean_assignee("pi \t riftpipe\n2").unwrap().as_deref(),
        Some("pi riftpipe 2")
    );
    assert_eq!(clean_assignee("   ").unwrap(), None);
    assert!(clean_assignee(&"x".repeat(MAX_ASSIGNEE_LEN + 1)).is_err());
    assert!(clean_assignee("a\u{0000}b").is_err());
    assert_eq!(
        assignee_choices(&["unseen", "riftpipe", " unseen", "", EVERYONE, "agents"]),
        vec![EVERYONE, "agents", "riftpipe", "unseen"]
    );
}

// ---------------------------------------------------------------------------
// reload
// ---------------------------------------------------------------------------

#[test]
fn reload_planner_incremental_noop_and_full_fallback() {
    assert!(is_ignored_watch_path(".riftpipe-sync/state"));
    assert!(is_ignored_watch_path(".riftpipe-sync.json"));
    assert!(is_ignored_watch_path("tickets/tk_1/.riftboard-tmp.123"));
    assert!(is_ignored_watch_path("events/.dev1.lock"));
    assert!(!is_ignored_watch_path("tickets/tk_1/row.toml"));

    assert_eq!(
        plan_reload([".riftpipe-sync.json", "tickets/tk_1/.riftboard-tmp.9"], 20),
        ReloadPlan::Noop
    );
    assert_eq!(
        plan_reload(
            [
                "tickets/tk_1/row.toml",
                "tickets/tk_1/comments/2026__a.md",
                "archive/tk_2/card.md",
                ".riftpipe-sync/log",
            ],
            20
        ),
        ReloadPlan::Cards(BTreeSet::from(["tk_1".into(), "tk_2".into()]))
    );
    assert_eq!(plan_reload(["board.md"], 20), ReloadPlan::Full);
    assert_eq!(plan_reload(["riftpipe-board.toml"], 20), ReloadPlan::Full);

    // Threshold: > max(16, total_cards / 2) falls back to Full.
    let seventeen: Vec<String> = (0..17).map(|i| format!("tickets/tk_{i}/row.toml")).collect();
    assert_eq!(changed_card_ids(&seventeen, 20), None);
    assert!(changed_card_ids(&seventeen, 40).is_some());
}

// ---------------------------------------------------------------------------
// decisions
// ---------------------------------------------------------------------------

#[test]
fn decisions_parse_format_match_and_auto_untag() {
    let desc = "\
Context before.

```markdown
## Decision: ignored-in-fence
1. Nope
```

## Decision: tui-stack

Which stack should the riftboard TUI use?

1. **(Recommended)** Rust `ratatui` on `riftpipe` crates + shared `riftboard-core`.
2. Deno TUI on `cli/` + `src/`.
3. Pause until after the board-server cards.

## Decision: confirm-mode

Should 1-key answers require confirmation?

1. Post immediately with 10s undo.
2. Always prompt [y/N].

## Notes

Extra notes.
";
    let blocks = parse_decisions(desc);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].slug.as_deref(), Some("tui-stack"));
    assert_eq!(
        blocks[0].question,
        "Which stack should the riftboard TUI use?"
    );
    assert_eq!(blocks[0].options.len(), 3);
    assert_eq!(blocks[0].recommended, Some(1));
    assert!(blocks[0].options[0].recommended);
    assert!(!blocks[0].options[1].recommended);

    // Unmarked decision has recommended = None so one-key `y` stays disabled.
    assert_eq!(blocks[1].slug.as_deref(), Some("confirm-mode"));
    assert_eq!(blocks[1].recommended, None);

    let answer1 = format_decision_option(
        blocks[0].slug.as_deref(),
        1,
        &blocks[0].options[0].text,
        None,
    );
    assert_eq!(
        answer1,
        "Decision [tui-stack]: 1 (Rust `ratatui` on `riftpipe` crates + shared `riftboard-core`.)"
    );
    assert_eq!(
        format_decision_option(Some("tui-stack"), 1, "ignored", Some("keep configurable")),
        "Decision [tui-stack]: 1 \u{2014} keep configurable"
    );
    assert_eq!(format_decision_text(None, "Defer"), "Decision: Defer");

    assert!(comment_answers_decision(&answer1, Some("tui-stack")));
    assert!(comment_answers_decision(
        "\n  decision [TUI-STACK]: 2\nmore",
        Some("tui-stack")
    ));
    assert!(!comment_answers_decision(&answer1, Some("confirm-mode")));
    assert!(!comment_answers_decision(&answer1, None));
    assert!(comment_answers_decision("Decision: Defer", None));

    let tags = vec!["owner-decision".to_string()];
    // Two open decisions -> answering only the first does NOT auto-untag.
    assert!(!resolves_last_open_decision(
        desc,
        &tags,
        &Vec::<String>::new(),
        Some("tui-stack")
    ));
    // Once first is answered, only confirm-mode remains -> answering it auto-untags.
    let comments = vec![answer1];
    assert_eq!(open_decisions(desc, &comments).len(), 1);
    assert!(resolves_last_open_decision(
        desc,
        &tags,
        &comments,
        Some("confirm-mode")
    ));

    // Fallback: #owner-decision card with no ## Decision block.
    assert!(has_fallback_decision("Plain description", &tags, &Vec::<String>::new()));
    assert!(card_has_open_decision("Plain description", &tags, &Vec::<String>::new()));
    assert!(resolves_last_open_decision(
        "Plain description",
        &tags,
        &Vec::<String>::new(),
        None
    ));
    assert!(!has_fallback_decision(
        "Plain description",
        &tags,
        &["Decision: go ahead"]
    ));
}
