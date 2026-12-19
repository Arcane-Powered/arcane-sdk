# Arcane SDK & Publisher Portal docs

Source MDX pages for the SDK and Publisher portal sections of [docs.arcane-powered.com](https://docs.arcane-powered.com) (built and hosted from `arcane-powered-mvp/docs` on Cloudflare Pages).

## Preview locally

From `arcane-powered-mvp`:

```bash
SDK_DOCS_DIR=/path/to/arcane-sdk/documentation bun run --filter @arcane/docs dev
```

## Structure

- `sidebar.json` — navigation tabs and page order for `SDK` and `Publisher portal`
- `index.mdx` / `get-the-sdk.mdx` / `quickstart.mdx` — getting started
- `contributing.mdx` — PRs, SemVer, merge queue, and releases
- `concepts/` — client lifecycle, ownership, sessions, achievements, saves, friends, lobbies, errors
- `engines/` — Unity, Unreal, and Web integrations
- `reference/` — Rust API and C ABI
- `portal/` — studio setup, store page, builds, review, pricing, selling tools
