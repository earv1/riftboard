# Security

Report a vulnerability privately through GitHub's "Report a vulnerability" on
[earv1/riftboard](https://github.com/earv1/riftboard/security/advisories/new) — not in a public issue.

riftboard's own code is the kanban app: the CLI, the web UI, and the glue that vendors riftpipe. Most
security-relevant behavior — the sync protocol, the sealing and access-control model, the crypto — comes
from [riftpipe](https://github.com/earv1/riftpipe), which riftboard depends on at a pinned tag
(docs/riftpipe.md). Report a protocol or crypto issue to riftpipe's own
[SECURITY.md](https://github.com/earv1/riftpipe/blob/v0.1.0/SECURITY.md).
