# Conventions

## Source text

Code comments, log and error messages, and test names describe behavior directly. They never cite a document, ADR, issue or PR (no `See docs/...`, `Fixes #42`, `issue_42_...`).

Commit messages and PR descriptions may reference issues (e.g. `Fixes #42`).

## User-facing text

Texts that users read live in `locales/`, one file per language with the same keys. Sources name the key and never contain the text. Values go into placeholders such as `%{name}`; sentences are never put together from pieces.
