# Contributing

Grail is a personal local fork; there is no issue tracker workflow, CI, or release process. Changes are distributed under the MIT license (see [LICENSING.md](LICENSING.md)).

- Set up and build as described in [README.md](README.md). Validation commands for each component are in [AGENTS.md](AGENTS.md); working rules are in [CLAUDE.md](CLAUDE.md).
- Keep changes focused, and add a regression test for behavior that can regress (see `.agents/skills/testing/SKILL.md`).
- Never commit credentials, meeting content, or other private data. Record the upstream revision and license before reusing third-party material.
