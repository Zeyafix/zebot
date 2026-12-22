---
name: ze-pr
description: Draft, review, create, and update pull requests with plain English outcome-focused titles, a concise body, honest testing results, and before/after evidence for visual changes. Use when preparing a PR title or description, opening a PR, or updating its presentation.
---

# Ze PR

Write every PR title, body section, media label, and generation credit in English. Explain the change to a reader who has not seen the conversation or diff. Favor clarity and brevity over exhaustive detail.

## Understand the PR

- Read applicable repository instructions and inspect the complete diff against the intended base branch (`main` for normal Zebot PRs, or the designated integration branch for stacked work). The final diff is the source of truth for the title and body.
- Review linked GitHub Issues (including parent or child issues when applicable) and verify their acceptance criteria before claiming completion.
- Identify the problem for the host, Discord member, developer, or agent, then the solution and resulting behavior. For maintenance, CI, or documentation changes, explain the benefit to developers or agents without inventing a product feature.
- Gather the checks actually performed and determine whether the diff changes any visible UI (such as Discord embeds, interactive components, or a local interface), including motion or other behavior over time.
- When the scope changes during review or rework, rewrite the title and body around the final implementation. Leave out abandoned approaches and conversational history unless they explain a relevant tradeoff.

## Write the title

Use `type(scope): plain English outcome`, matching `ze-commit` conventions. Choose a conventional type such as `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, or `chore` that matches the change. Use a short scope when it helps; omit it otherwise.

Mark breaking changes with `!` immediately before the colon (for example, `feat(api)!: require string snowflake IDs in local HTTP requests`).

Write a simple, human-readable description of what becomes possible, what gets fixed, or what becomes easier. Use an imperative verb such as `let`, `keep`, `restore`, or `prevent`. Aim for about 72 characters or fewer so titles do not truncate in PR lists, without losing clarity. Keep implementation details, class and function names, file paths, and algorithms out of the description; an established technical area name may remain in the scope. Omit the final period.

Examples, assuming the diff supports the stated outcome:

- Weak: `feat(youtube): implement audio pipeline`
  Better: `feat(youtube): let Discord members play YouTube audio in voice chat`
- Weak: `fix(audio): fix stream teardown`
  Better: `fix(audio): stop playback cleanly when everyone leaves voice chat`
- Weak: `docs(skills): add PR instructions`
  Better: `docs(skills): help agents explain what a PR changes for users`

## Write the body

Use the following sections in this exact order. Begin the body with `## Summary`; place no introduction above it. Include `## UI Changes` and `## Breaking Changes & Risks` only when applicable. Always include `## Summary` and `## Testing`, then finish with the generation credit.

### Summary

In one short plain-English paragraph, explain the problem first, then the solution and resulting behavior. Name the affected person or workflow (host, Discord member, developer, or agent) and describe only outcomes supported by the diff.

Do not add a separate `## Changes` section. When a PR spans several distinct user- or developer-visible capabilities that would crowd a single paragraph, add 2–5 short, plain-English outcome bullets directly below the paragraph, starting each bullet with an imperative verb.

Keep file lists, symbol names, commit recaps, and raw snapshot counts out of the body — GitHub's diff (and any automated `PR Impact` summary) already presents those. Mention an impact snapshot shift only when explaining why a non-obvious change or warning is expected.

End `Summary` with a separate line linking related GitHub Issues when applicable:

- Use `Closes #N` or `Fixes #N` only when the PR targets `main` and satisfies every acceptance criterion of that Issue.
- Use `Addresses #N` or `Part of #N` for partial work, parent/umbrella Issues, or stacked PRs targeting an integration branch.
- Omit the Issue line when there is no tracked Issue.

Hypothetical Zebot example:

> When everyone left a Discord voice channel, Zebot stayed connected and kept streaming YouTube audio until the host stopped it manually. The bot now leaves the channel and stops playback automatically once no members remain, freeing local resources immediately.
>
> Closes #12

### UI Changes (conditional)

Include this section only when the PR changes visible UI (such as Discord embeds, interactive components, or a local interface). Match the evidence to the change:

- Static visual changes: include one `Before` image and one `After` image per affected surface.
- Dynamic visual changes, such as animations or transitions: include one short `Before` video and one short `After` video. Each video's actual encoded resolution must be **1920 x 1080 pixels**, and all relevant text must be readable during playback. Verify the saved videos; setting a viewport alone does not establish the recording resolution. Use framing and scale that keep text legible; enlarging an unreadable recording is insufficient.
- New views or interactive flows: when adding a view or component that did not exist before, capture the prior entry point or parent view as `Before` and the new view as `After`.
- If the PR contains both distinct static and dynamic visual changes, include pairs for both.

Present static `Before` and `After` image pairs side-by-side in a two-column Markdown table (`| Before: ... | After: ... |`) so comparisons stay compact and scannable. Keep videos in clearly labeled paragraphs so GitHub renders inline video players cleanly.

Label each item `Before` or `After` and briefly identify the demonstrated change. Use the same representative data, scenario, viewport, theme, and framing within each pair so the comparison is meaningful. For videos, show the same short interaction from start to finish.

Capture real behavior from the PR's base and final versions. Capture the baseline before editing when practical; otherwise use an isolated checkout without disturbing the user's work. Do not fabricate screenshots, recordings, or claims about observed behavior.

Keep all temporary PR images, videos, and intermediate captures inside `temp/` (for example `temp/pr/`). Upload the final media as GitHub PR attachments or to an authorized external artifact service, and reference the hosted media in the body. Never stage or commit PR media to Git, a repository asset directory, or another repository branch. Local filesystem paths are not usable PR attachments. Remove temporary PR files from `temp/` once publication succeeds and they are no longer needed.

If capture or upload is unavailable, finish the reviewable text and report the specific missing evidence. Do not publish a visual PR with fabricated evidence, broken links, or media placeholders; resume publication once the required media is available.

#### Upload media with GitHub CLI

Check `gh pr create --help` or `gh pr edit --help` for `--attach` before choosing a browser upload or asking the user to sign in. When supported, prefer `gh` to upload images and videos using its existing authentication.

Store the temporary body and media in `temp/pr/` (never committed to Git). Reference static images inside the Markdown comparison table in `--body-file`, for example:

```markdown
| Before: plain text queue reply | After: formatted queue embed |
| --- | --- |
| ![Before: plain text queue reply](./before.png) | ![After: formatted queue embed](./after.png) |
```

Then pass both files:

```bash
gh pr create --base main --head <branch> --title '<title>' --body-file temp/pr/body.md --attach temp/pr/before.png --attach temp/pr/after.png
gh pr edit <number> --body-file temp/pr/body.md --attach temp/pr/before.mp4 --attach temp/pr/after.mp4
```

Paths referenced in `--body-file` are relative to that file's directory, with the working directory as fallback. `gh` rewrites matching references to hosted attachment URLs; unreferenced attachments are appended. Image alt text can also follow the attachment path after `#`; videos have no alt text. The video resolution and readability requirements above still apply.

A partial attachment failure can return a nonzero exit code after the PR has already been created or updated. Read its reported URL and current body before retrying; check for an existing PR by head branch before repeating creation. Repair missing media on the existing PR and verify the hosted files and rendered body. Use a browser or another authorized upload route if the installed CLI lacks attachment support or its upload cannot complete.

### Breaking Changes & Risks (conditional)

Omit this section when none apply; never write "None". Include concise bullets whenever the PR introduces:

- **Breaking changes** (paired with `!` in the title): what becomes incompatible and how hosts, Discord members, or AI agents adapt or migrate.
- **Accepted risks**: any risk explicitly accepted by the developer, why it was accepted, and the follow-up Issue tracking remediation when applicable.
- **Notable tradeoffs or boundaries**: non-obvious architectural tradeoffs or intentionally deferred scope reviewers need to know up front.

### Testing

Keep this section concise, scannable, and strictly honest. State the platform and toolchain once at the top, then summarize related passing checks in short bullets. When more than about five distinct commands were run, keep a crisp summary visible and place the detailed command list in a collapsible `<details>` block.

Distinguish passing checks from failures and blocked checks. Never imply a check passed merely because it was planned or a test file exists. If no checks were run, say so and give the reason. Keep results aligned with the final code and rerun affected checks after review changes when needed.

Record in `Not run` only relevant checks that automation does not cover or that were intentionally skipped locally (for example, live Discord voice playback or external network checks). Do not add boilerplate stating that GitHub Actions CI is pending — GitHub already displays live check status, and that text becomes stale once checks finish.

For `perf` PRs that include environment measurements (such as `temp/bench/` runs, `/play` startup latency, or resource usage), report a compact `Before → After` table stating the machine/environment, scenario, and sample count.

Account for Zebot project requirements without filler:

- When the PR changes product behavior, concisely state how the applicable requirements were verified and call out any remaining gaps: reversible actions (inverse states), equivalent human and agent interaction, alignment of code/architecture/tests/Issues (zero Rust source comments, no stray Markdown), a single authoritative source of data, and temporary files kept inside `temp/` (and untracked).
- When the PR does not change product behavior (docs, skills, CI, tooling, or behavior-preserving refactors), do not pad boilerplate bullets (such as claiming reversibility via `git revert`). State in one short line that product behavior is unchanged and note only the invariants that actually apply.

### Generation credit

Finish the body with a horizontal rule (`---`) followed by one italicized sentence identifying the actual model, application, and harness that generated the PR. Use a consistent human-readable model name from the active runtime's supplied identity or authoritative configuration rather than raw internal identifiers; do not copy the example as a fixed signature or guess missing details. When a detail is unavailable, state that it is unavailable in the credit.

Example for the matching runtime only:

```markdown
---
_Generated by GPT-6.1 Sol in T3 Code using the Codex harness._
```

## Create or update the PR when requested

For a title or body request, return the requested text without changing remote state. When asked to create or update a PR, confirm the repository, base branch (`main` by default in Zebot), head branch, and existing PR from available context, then use the prepared title, body, and required media. The skill itself does not authorize unrelated commits, pushes, merges, or external uploads.

Use structured tool arguments for multiline bodies. With `gh`, write the exact body to a temporary file inside `temp/` (for example `temp/pr/body.md`) and pass it with `--body-file` so Markdown and newlines are preserved. Never stage or commit temporary PR files, and delete them from `temp/` after publication succeeds.

When T3 Code provides PR linking tools, register every PR created or worked on with `link_pull_request` immediately after creation or starting work. Before finishing, use `list_thread_pull_requests` and register any missing PR from this task.

Read back the resulting PR and verify the title, section order, Issue links, rendered media and tables, testing claims, and final credit. When follow-up commits during review change scope or verification results, update the PR description so it matches the final diff. Report the PR URL and any unresolved limitation. If publication fails, preserve the prepared text and media in `temp/pr/`, report the failure, and avoid creating duplicate PRs when retrying.
