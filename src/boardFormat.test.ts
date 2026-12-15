import assert from "node:assert/strict";
import { appendSection, isValidRepo, liveCardFromFiles, parseBoardMd, rowProblem, rowProblemText, UNKNOWN_COLUMN } from "./boardFormat.ts";

Deno.test("appendSection — appends a block, with or without a heading, after a blank line", () => {
  assert.equal(appendSection("", "x"), "x");
  assert.equal(appendSection("a\n\n", "b"), "a\n\nb");
  assert.equal(appendSection("a", " notes ", "Grooming"), "a\n\n## Grooming\n\nnotes");
});

Deno.test("parseBoardMd — an optional `repo: owner/name` line names the board's GitHub repo; columns and title ignore it", () => {
  const text = "# riftpipe\n\nrepo: earv1/riftpipe\n\n- Todo\n- Done\n";
  assert.deepEqual(parseBoardMd(text), { title: "riftpipe", columns: ["Todo", "Done"], repo: "earv1/riftpipe" });
  assert.equal(parseBoardMd("# B\n\n- Todo\n").repo, null);
  // Not a repo: left unset (and never a column or the title).
  for (const bad of ["repo: earv1", "repo: https://github.com/earv1/riftpipe", "repo: a/b c", "repo: -x/y", "repo: x/..", "repo:"]) {
    assert.equal(parseBoardMd(`# B\n${bad}\n- Todo\n`).repo, null, bad);
  }
  assert.equal(parseBoardMd("# B\nrepo:   o-1/n.a_me  \n").repo, "o-1/n.a_me");
  // The first valid one wins.
  assert.equal(parseBoardMd("repo: a/b\nrepo: c/d\n").repo, "a/b");
});

Deno.test("isValidRepo — owner/name as GitHub allows", () => {
  for (const ok of ["earv1/riftpipe", "a/b", "my-org/my.repo_1"]) assert.equal(isValidRepo(ok), true, ok);
  for (const bad of ["", "earv1", "a/b/c", "-a/b", "a/", "/b", "a/b c", "a/.", "a/..", "a b/c"]) assert.equal(isValidRepo(bad), false, bad);
});

Deno.test("parseBoardMd — a column listed twice counts once, where it first appears", () => {
  assert.deepEqual(parseBoardMd("# B\n- Todo\n- Review\n- Done\n- Review\n").columns, ["Todo", "Review", "Done"]);
  // In any case: two devices adding `review` and `Review` at once.
  assert.deepEqual(parseBoardMd("# B\n- Todo\n- review\n- Review\n- Done\n").columns, ["Todo", "review", "Done"]);
});

Deno.test("rowProblem — null for a column of the board; else why the row doesn't place the card", () => {
  const cols = ["Todo", "Doing", "Done"];
  assert.equal(rowProblem('column = "Doing"\ndone = false\nposition = 1\n', cols), null);
  // A healthy row with other odd lines still places the card.
  assert.equal(rowProblem('column = "Todo"\n<<<<<<< ours\n', cols), null);
  assert.deepEqual(rowProblem(null, cols), { kind: "row-missing" });
  assert.deepEqual(rowProblem("", cols), { kind: "column-missing" });
  assert.deepEqual(rowProblem('assignee = "everyone"\n', cols), { kind: "column-missing" });
  assert.deepEqual(rowProblem('column = ""\nposition = 1\n', cols), { kind: "column-missing" });
  assert.deepEqual(rowProblem('column = "Nowhere"\ndone = true\n', cols), { kind: "column-unknown", column: "Nowhere" });
  assert.deepEqual(rowProblem('column = "todo"\n', cols), { kind: "column-unknown", column: "todo" });
  assert.deepEqual(rowProblem("<<<<<<< ours\n>>>>>>> theirs\n", cols), { kind: "row-unreadable" });
  assert.deepEqual(rowProblem('column = "Todo\nposition = 1\n', cols), { kind: "row-unreadable" });
  assert.deepEqual(rowProblem("# a comment\n\n", cols), { kind: "column-missing" });
  assert.deepEqual(rowProblem('column = "Todo"\n', []), { kind: "column-unknown", column: "Todo" });
});

Deno.test("rowProblemText — the Unknown column's line per card", () => {
  assert.equal(rowProblemText({ kind: "row-missing" }), "row.toml missing");
  assert.equal(rowProblemText({ kind: "row-unreadable" }), "row.toml unreadable");
  assert.equal(rowProblemText({ kind: "column-missing" }), "column missing");
  assert.equal(rowProblemText({ kind: "column-unknown", column: "Nowhere" }), "column “Nowhere” doesn't exist");
});

Deno.test("liveCardFromFiles — a healthy row reads as before (no rowProblem); a broken one is in Unknown, open, its other fields kept", () => {
  const cols = ["Todo", "Doing", "Done"];
  const healthy = liveCardFromFiles("tk_1", "# A\n", 'column = "Done"\ndone = true\nposition = 2\ntag-bug = true\n', cols);
  assert.equal(healthy.column, "Done");
  assert.equal(healthy.done, true);
  assert.equal("rowProblem" in healthy, false);
  const lost = liveCardFromFiles("tk_2", "# B\n", 'assignee = "everyone"\nposition = 3\ntag-bug = true\n', cols);
  assert.equal(lost.column, UNKNOWN_COLUMN);
  assert.equal(lost.done, false);
  assert.deepEqual(lost.rowProblem, { kind: "column-missing" });
  assert.deepEqual([lost.title, lost.position, lost.assignee, lost.tags], ["B", 3, "everyone", ["bug"]]);
  const bogus = liveCardFromFiles("tk_3", "# C\n", 'column = "Done2"\ndone = true\n', cols);
  assert.deepEqual([bogus.column, bogus.done, bogus.rowProblem], [UNKNOWN_COLUMN, false, { kind: "column-unknown", column: "Done2" }]);
  assert.deepEqual(liveCardFromFiles("tk_4", "# D\n", null, cols).rowProblem, { kind: "row-missing" });
});
