# $Feature Title$

$One concise paragraph describing user-visible behavior, persistence or side effects, and recovery paths from the user view.$

<!-- Save under features/<feature-slug>.md. Remove placeholders and comments. Keep all four H2 headings in this exact order and omit implementation internals. -->

## Sub-features

- `$feature-happy$` $Primary user action and observable outcome.$
- `$feature-boundary$` $Boundary input or rejection path (`F<n>-E<m>`) and recovery behavior.$
- `$feature-side-effect$` $Persistent state confirmed from a second view, file, or database readback.$

## How to get to it (user view)

- $Primary interface button, menu item, route, or keyboard shortcut.$
- $Secondary entry point or command-line invocation (if supported).$

## Driving it with $HARNESS_NAME$

Preconditions:

- $APP_NAME$ is healthy at `$<url-or-binary>$` and `$<doctor-command>$` passes against the disposable data directory.
- Baseline fixtures are seeded (`$<fixture-summary>$`).
- Automated end-to-end spec: `$<exact command to run this feature's spec>$`.

Steps:

- **$Step 1 Label$.** $User action.$ Run `$<exact command or action>$`. $Concrete observable state change.$
- **$Step 2 Label$.** $Rejection or boundary trigger.$ Run `$<exact command or action>$`. $Expected error state and recovery.$
- **$Confirm persistence$.** $Reopen or query from a second read-only view.$ Run `$<exact readback command>$`. $Saved value matches expected state.$
- **$Proof$.** Capture action and resulting state to `$<artifact-dir>/<feature-slug>/$`.

## Gotchas

- $Concrete wait signal, focus rule, or input normalization quirk.$
- $Unmet seed precondition or cleanup boundary.$
