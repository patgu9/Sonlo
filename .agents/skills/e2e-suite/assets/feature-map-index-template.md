# $APP_NAME$ Verification Map

This directory is the maintained map for end-to-end verification of user-facing behavior in $APP_NAME$. Read this index before driving the app, then follow the matching feature file and linked test spec.

<!-- Colocate beside the chosen runbook: .agents/skills/verify-<app>/features/README.md or <e2e_root>/features/README.md. Remove placeholders and comments. Keep implementation internals out of this map. -->

## Baseline Preconditions

- Launch $APP_NAME$ at `$<url-or-entry>$` with an isolated disposable data directory (`$<ENV_VAR>=/tmp/<app>-verify-$RUN_ID$`).
- Seed baseline fixtures: `$<exact seed items or seed command>$`.
- Run `$<doctor-command>$` to verify the URL or port, disposable data directory, and current build revision.
- Drive only an isolated instance started by this verification run. If concurrent isolation is impossible, halt as `blocked`.

## Unreachable Reporting

- Report any unreachable path as `verified-unreachable` with the unmet prerequisite and exact route tried.

## Features

- [$Feature 1 Title$](./$feature-1-slug$.md) — $One-line user-facing scope$ (Spec: `$<path-to-e2e-spec>$`)
- [$Feature 2 Title$](./$feature-2-slug$.md) — $One-line user-facing scope$ (Spec: `$<path-to-e2e-spec>$`)
