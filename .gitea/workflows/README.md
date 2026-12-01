# No workflows run on Gitea

This folder is intentionally empty of workflow files.

- Gitea reads `.gitea/workflows` first and falls back to `.github/workflows` only when this
  folder does not exist. Keeping the folder (with no `.yml` / `.yaml` file) stops Gitea from
  running the GitHub workflows on its own runner.
- CI, packaging and releases run on GitHub Actions only (`huaninstratech/i-alo`):
  - push to `main`: tests and packages;
  - tag `v*`: the full release.
- As a second guard, the root jobs in `.github/workflows/*.yml` are skipped unless
  `github.server_url` is `https://github.com`.

Do not add workflow files here unless builds should run on the Gitea runner again.
