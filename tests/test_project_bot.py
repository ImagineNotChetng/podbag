"""Exercise project decisions without reading credentials or writing to GitHub."""

from pathlib import Path
import sys
import unittest
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "dev" / "ci"))
import project_bot as bot


def page(nodes, cursor=None):
    return {"nodes": nodes, "pageInfo": {"hasNextPage": bool(cursor), "endCursor": cursor}}


def pull(reviews=0, **fields):
    return {
        "id": "pr", "number": 438, "state": "OPEN",
        "closingIssuesReferences": {"totalCount": 0},
        "repository": {"nameWithOwner": "SteelCrab/podbag"},
        "reviews": {"totalCount": reviews}, "comments": page([]), **fields,
    }


def issue(*pulls):
    return {"id": "issue", "number": 437, "closedByPullRequestsReferences": page(pulls)}


def comment(body, login="SteelCrab"):
    return {"author": {"login": login}, "body": body}


class Decisions(unittest.TestCase):
    @patch.object(sys, "argv", ["project_bot.py", "--issues-only"])
    @patch.object(bot, "open_issues", return_value={"a": (1, bot.TODO), "b": (2, bot.REVIEW)})
    @patch("builtins.print")
    def test_preview_lists_each_issue_without_project_access(self, output, issues):
        with patch.object(bot, "read_project") as project:
            bot.main()
            project.assert_not_called()
        output.assert_any_call("#1 -> " + bot.TODO)
        output.assert_any_call("#2 -> " + bot.REVIEW)

    def test_no_active_pr(self):
        self.assertEqual(bot.issue_status(issue()), bot.TODO)
        self.assertEqual(bot.issue_status(issue(pull(1, state="CLOSED"))), bot.TODO)
        foreign = pull(1, repository={"nameWithOwner": "someone/other"})
        self.assertEqual(bot.issue_status(issue(foreign)), bot.TODO)

    def test_one_issue_multiple_prs(self):
        self.assertEqual(bot.issue_status(issue(pull(), pull(1))), bot.REVIEW)
        self.assertEqual(bot.issue_status(issue(pull(1, state="CLOSED"), pull())), bot.ACTIVE)
        self.assertEqual(bot.issue_status(issue(pull(state="MERGED"), pull())), bot.ACTIVE)

    def test_only_review_feedback_counts(self):
        comments = [comment("## Code Review", "contributor"), comment("Thanks!"),
                    comment("> ## Code Review"), {"author": None, "body": "## Code Review"}]
        self.assertEqual(bot.issue_status(issue(pull(comments=page(comments)))), bot.ACTIVE)
        for heading in ("## Code Review", "## Verification Required"):
            pr = pull(comments=page([comment(f"Hello\r\n{heading}\r\nDetails")]))
            self.assertEqual(bot.issue_status(issue(pr)), bot.REVIEW)

    @patch.object(bot, "graphql")
    def test_feedback_on_later_page(self, api):
        api.return_value = {"node": {"comments": page([comment("## Code Review")])}}
        self.assertTrue(bot.reviewed(pull(comments=page([], "next"))))
        api.assert_called_once_with(bot.COMMENTS, id="pr", after="next")

    @patch.object(bot, "graphql")
    def test_issue_pagination(self, api):
        api.side_effect = [
            {"repository": {"issues": page([issue()], "cursor")}},
            {"repository": {"issues": page([dict(issue(pull()), id="other", number=3)])}},
        ]
        self.assertEqual(bot.open_issues(), {"issue": (437, bot.TODO), "other": (3, bot.ACTIVE)})
        self.assertEqual(api.call_args, call(bot.ISSUES, after="cursor"))

    @patch.object(bot, "graphql")
    def test_only_standalone_pulls_across_pages(self, api):
        linked = pull(id="linked", closingIssuesReferences={"totalCount": 2})
        api.side_effect = [
            {"repository": {"pullRequests": page([linked, pull()], "more")}},
            {"repository": {"pullRequests": page([pull(1, id="other", number=370)])}},
        ]
        self.assertEqual(bot.standalone_pulls(), {
            "pr": (438, bot.ACTIVE), "other": (370, bot.REVIEW),
        })
        self.assertEqual(api.call_args, call(bot.PULLS, after="more"))

    def test_incomplete_links_fail_before_writes(self):
        item = issue()
        item["closedByPullRequestsReferences"]["pageInfo"]["hasNextPage"] = True
        with self.assertRaisesRegex(ValueError, "#437"):
            bot.issue_status(item)


def card(content, status=None, archived=False):
    return {"id": "card-" + content["id"], "content": content, "isArchived": archived,
            "fieldValueByName": {"optionId": status} if status else None}


def project(cards, cursor=None):
    options = [{"id": name, "name": name} for name in (bot.TODO, bot.ACTIVE, bot.REVIEW, bot.DONE)]
    return {"user": {"projectV2": {"id": "project", "field": {"id": "status", "options": options},
                                    "items": page(cards, cursor)}}}


def update(item, status):
    return call(bot.UPDATE, project="project", field="status", item=item, option=status)


@patch.object(bot, "graphql")
class ProjectSync(unittest.TestCase):
    def setUp(self):
        standalone = patch.object(bot, "standalone_pulls", return_value={})
        self.pulls = standalone.start()
        self.addCleanup(standalone.stop)
        output = patch("builtins.print")
        self.output = output.start()
        self.addCleanup(output.stop)

    def test_add_once_then_no_change(self, api):
        targets = {"issue": (437, bot.TODO)}
        api.side_effect = [project([]), {"addProjectV2ItemById": {"item": {"id": "card-issue"}}},
                           {}, project([card(dict(issue(), repository=pull()["repository"]), bot.TODO)])]
        bot.sync(targets, True)
        bot.sync(targets, True)
        self.assertEqual(api.call_args_list, [
            call(bot.PROJECT, after=None), call(bot.ADD, project="project", content="issue"),
            update("card-issue", bot.TODO), call(bot.PROJECT, after=None),
        ])

    def test_completed_and_merged_only(self, api):
        closed = dict(issue(), repository=pull()["repository"], stateReason="COMPLETED")
        skipped = dict(closed, id="skipped", stateReason="NOT_PLANNED")
        api.side_effect = [project([card(closed), card(skipped)], "more"),
                           project([card(pull(state="MERGED"))]), {}, {}]
        bot.sync({}, True)
        self.assertEqual(api.call_args_list[1:], [
            call(bot.PROJECT, after="more"), update("card-issue", bot.DONE),
            update("card-pr", bot.DONE),
        ])

    def test_existing_pr_card_and_archived_issue(self, api):
        self.pulls.return_value = {"pr": (438, bot.REVIEW)}
        archived = card(dict(issue(), repository=pull()["repository"]), archived=True)
        api.side_effect = [project([archived, card(pull(1)), {"content": None}]), {}]
        bot.sync({"issue": (437, bot.ACTIVE)}, True)
        self.assertEqual(api.call_args_list[1:], [update("card-pr", bot.REVIEW)])

    def test_dry_run(self, api):
        api.return_value = project([])
        bot.sync({"issue": (437, bot.ACTIVE)}, False)
        self.output.assert_any_call("Add #437 -> " + bot.ACTIVE)
        api.assert_called_once_with(bot.PROJECT, after=None)

    def test_unknown_status_stops_writes(self, api):
        api.return_value = project([])
        api.return_value["user"]["projectV2"]["field"]["options"].pop()
        with self.assertRaisesRegex(ValueError, "Status"):
            bot.sync({"issue": (437, bot.ACTIVE)}, True)
        api.assert_called_once_with(bot.PROJECT, after=None)

    def test_failed_add_does_not_update_another_card(self, api):
        api.side_effect = [project([]), RuntimeError("permission denied")]
        with self.assertRaisesRegex(RuntimeError, "permission denied"):
            bot.sync({"issue": (437, bot.TODO)}, True)
        self.assertEqual(api.call_count, 2)

    def test_unlinked_issue_returns_to_todo(self, api):
        current = card(dict(issue(), repository=pull()["repository"]), bot.REVIEW)
        api.side_effect = [project([current]), {}]
        bot.sync({"issue": (437, bot.TODO)}, True)
        self.assertEqual(api.call_args_list[1:], [update("card-issue", bot.TODO)])

    def test_link_archives_duplicate_only_after_issue_is_added(self, api):
        linked = pull(closingIssuesReferences={"totalCount": 1})
        api.side_effect = [project([card(linked)]),
                           {"addProjectV2ItemById": {"item": {"id": "new"}}}, {}, {}]
        bot.sync({"issue": (437, bot.ACTIVE)}, True)
        self.assertEqual(api.call_args_list[1:], [
            call(bot.ADD, project="project", content="issue"), update("new", bot.ACTIVE),
            call(bot.ARCHIVE, project="project", item="card-pr"),
        ])

    def test_unlink_restores_existing_card_once(self, api):
        self.pulls.return_value = {"pr": (438, bot.REVIEW)}
        api.side_effect = [project([card(pull(), bot.ACTIVE, archived=True)]), {}, {},
                           project([card(pull(), bot.REVIEW)])]
        bot.sync({}, True)
        bot.sync({}, True)
        self.assertEqual(api.call_args_list, [
            call(bot.PROJECT, after=None), call(bot.RESTORE, project="project", item="card-pr"),
            update("card-pr", bot.REVIEW), call(bot.PROJECT, after=None),
        ])

    def test_standalone_added_and_closed_without_merge_archived(self, api):
        self.pulls.return_value = {"pr": (438, bot.ACTIVE)}
        api.side_effect = [project([]), {"addProjectV2ItemById": {"item": {"id": "card-pr"}}},
                           {}, project([card(pull(state="CLOSED"))]), {}]
        bot.sync({}, True)
        self.pulls.return_value = {}
        bot.sync({}, True)
        self.assertEqual(api.call_args_list, [
            call(bot.PROJECT, after=None), call(bot.ADD, project="project", content="pr"),
            update("card-pr", bot.ACTIVE), call(bot.PROJECT, after=None),
            call(bot.ARCHIVE, project="project", item="card-pr"),
        ])

    def test_preview_and_already_archived_duplicates_do_not_write(self, api):
        linked = pull(closingIssuesReferences={"totalCount": 1})
        api.side_effect = [project([card(linked)]), project([card(linked, archived=True)])]
        bot.sync({}, False)
        self.output.assert_any_call("Archive PR #438")
        bot.sync({}, True)
        self.assertEqual(api.call_args_list, [call(bot.PROJECT, after=None)] * 2)
