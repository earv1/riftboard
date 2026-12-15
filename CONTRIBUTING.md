# Contributing

riftboard is a one-person, experimental project. Issues are welcome. For anything bigger than a small
fix, open an issue to discuss it before you write a pull request.

## Build and test

You don't need hal or Docker for any of this — it all runs locally:

```sh
cd wasm && wasm-pack build --target web --out-dir pkg
deno install && deno task dev
deno test src/
deno test --allow-read --allow-write --allow-env cli/
```

The e2e suite needs a Chromium build (installed on first use):

```sh
bash e2e/run-crud-smoke.sh
```

The rest of `deploy/`, and `deploy/README.md`, are the maintainer's own CI and deploy tooling for a
private server. You don't need them.

## Pull requests

Pull requests are squash-merged: each one lands on `main` as a single commit, titled with the PR title and
described by the PR body, so write those as the commit message you want in the history. `main` keeps a linear
history (no merge commits, no force pushes). Your branch can have as many commits as you like; it is deleted after
the merge.

## Licensing

By contributing you agree that your contribution is licensed `AGPL-3.0-only`, like the rest of the
repo, with no additional terms or conditions. Inbound = outbound; there's no CLA.

## Security

Don't report a vulnerability in a public issue. See [SECURITY.md](SECURITY.md).
