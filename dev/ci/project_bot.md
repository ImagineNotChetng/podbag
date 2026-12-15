# Podbag project bot

The bot maintains [Podbag project 15](https://github.com/users/SteelCrab/projects/15).
It adds open issues and updates existing cards. Each issue has one card even
when several contributors open competing pull requests.

An open PR without a closing issue link gets its own card, including drafts
and dependency updates. Linking it to an issue archives the PR card. Removing
the last link or reopening an unlinked PR restores its card, even if manually
archived. Closing without merging archives the PR card. No cards are deleted.

| Project status | Rule |
| --- | --- |
| 📋 Todo | The issue is open with no open PR linked in this repository. |
| 🚧 In Progress | An open PR, linked or standalone, is awaiting maintainer feedback. |
| 🔍 In Review | SteelCrab submitted a review or posted a PR comment with a heading of `## Code Review` or `## Verification Required` on an open linked or standalone PR. |
| ✅ Done | GitHub closed the issue as completed, or a standalone PR card was merged. |

Use the Development sidebar or a closing keyword to link a PR. A mention
alone does not create a closing link. A review still counts after a push
or a request for changes. Closing an unmerged PR removes it from consideration.
The bot leaves archived issue cards, unrelated repositories and issues closed as
duplicates or not planned alone. It never closes issues or posts comments.

## Enable

1. In [Actions secrets](https://github.com/SteelCrab/podbag/settings/secrets/actions),
   set `PODBAG_PROJECT_TOKEN` to an expiring token with write access to the
   personal project and read access to Podbag issues, PRs and comments.
   The repository's default token cannot write to this user project.
2. Check [project workflows](https://github.com/users/SteelCrab/projects/15/workflows)
   for competing status rules. Keep the four option names above, including
   their icons. Automatic issue status sync can move a ready PR to review
   before the maintainer has reviewed it.
3. Merge both workflows and the bot script into main. Run **Podbag project bot**
   manually with Apply unchecked. Inspect the proposed changes.
4. Set the repository Actions variable `PODBAG_PROJECT_ENABLED` to `true`
   to enable automatic sync. Set it to `false` to pause automatic runs.
   Manual runs remain available in either mode.

## Verify

```sh
python3 -B -m unittest discover -s tests -p test_project_bot.py
python3 -B dev/ci/project_bot.py --issues-only
python3 -B dev/ci/project_bot.py
```

The first preview reads public issue data. The second compares it with
project cards and needs project read access. Pass `--apply` to write changes.
Manual runs of **Podbag project bot** default to preview mode.

The review signal runs without secrets. The sync job reads only the script
on main and current GitHub API data. It consumes no files from forks.
A scheduled run at minutes 17 and 47 of each hour catches manual link
changes, missed events and interrupted updates. A second run with unchanged
data writes nothing. Manual status edits can be overwritten on the next run.
