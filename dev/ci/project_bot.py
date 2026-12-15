"""Reconcile Podbag issue cards with current GitHub state. Writes require --apply."""

import argparse
import json
import re
import subprocess
import sys
from collections import Counter

TODO = "📋 Todo"
ACTIVE = "🚧 In Progress"
REVIEW = "🔍 In Review"
DONE = "✅ Done"
FEEDBACK = re.compile(r"^##[ \t]+(?:Code Review|Verification Required)[ \t]*\r?$", re.I | re.M)

PULL = """
fragment Pull on PullRequest {
  id number state repository { nameWithOwner }
  reviews(first: 1, author: "SteelCrab", states: [APPROVED, COMMENTED, CHANGES_REQUESTED, DISMISSED]) {
    totalCount
  }
  comments(first: 20) {
    nodes { author { login } body }
    pageInfo { hasNextPage endCursor }
  }
}
"""

ISSUES = """
query($after: String) {
  repository(owner: "SteelCrab", name: "podbag") {
    issues(first: 50, after: $after, states: OPEN) {
      pageInfo { hasNextPage endCursor }
      nodes {
        id number
        closedByPullRequestsReferences(first: 10) {
          nodes { ...Pull }
          pageInfo { hasNextPage }
        }
      }
    }
  }
}
""" + PULL

COMMENTS = """
query($id: ID!, $after: String!) {
  node(id: $id) {
    ... on PullRequest {
      comments(first: 100, after: $after) {
        nodes { author { login } body }
        pageInfo { hasNextPage endCursor }
      }
    }
  }
}
"""

PROJECT = """
query($after: String) {
  user(login: "SteelCrab") {
    projectV2(number: 15) {
      id
      field(name: "Status") {
        ... on ProjectV2SingleSelectField { id options { id name } }
      }
      items(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id isArchived
          fieldValueByName(name: "Status") {
            ... on ProjectV2ItemFieldSingleSelectValue { optionId }
          }
          content {
            ... on Issue { id number stateReason repository { nameWithOwner } }
            ... on PullRequest { ...Pull }
          }
        }
      }
    }
  }
}
""" + PULL

ADD = """
mutation($project: ID!, $content: ID!) {
  addProjectV2ItemById(input: {projectId: $project, contentId: $content}) {
    item { id }
  }
}
"""

UPDATE = """
mutation($project: ID!, $item: ID!, $field: ID!, $option: String!) {
  updateProjectV2ItemFieldValue(input: {
    projectId: $project, itemId: $item, fieldId: $field, value: {singleSelectOptionId: $option}
  }) { projectV2Item { id } }
}
"""


def graphql(query, **variables):
    command = ["gh", "api", "graphql", "-f", "query=" + query]
    for key, value in variables.items():
        if value is not None:
            command.extend(["-f", f"{key}={value}"])
    result = subprocess.run(command, capture_output=True, text=True, timeout=60)
    if result.returncode:
        reason = result.stderr.splitlines()[0] if result.stderr else "GitHub API failed"
        raise RuntimeError(reason)
    return json.loads(result.stdout)["data"]


def reviewed(pr):
    if pr["reviews"]["totalCount"]:
        return True
    comments = pr["comments"]
    while True:
        for comment in comments["nodes"]:
            author = comment["author"] or {}
            if author.get("login") == "SteelCrab" and FEEDBACK.search(comment["body"]):
                return True
        page = comments["pageInfo"]
        if not page["hasNextPage"]:
            return False
        comments = graphql(COMMENTS, id=pr["id"], after=page["endCursor"])["node"]["comments"]


def issue_status(issue):
    linked = issue["closedByPullRequestsReferences"]
    if linked["pageInfo"]["hasNextPage"]:
        raise ValueError(f"Incomplete PR list for issue #{issue['number']}")
    pulls = [pr for pr in linked["nodes"] if pr["state"] == "OPEN"
             and pr["repository"]["nameWithOwner"] == "SteelCrab/podbag"]
    if any(reviewed(pr) for pr in pulls):
        return REVIEW
    return ACTIVE if pulls else TODO


def open_issues():
    after = None
    targets = {}
    while True:
        issues = graphql(ISSUES, after=after)["repository"]["issues"]
        for issue in issues["nodes"]:
            targets[issue["id"]] = (issue["number"], issue_status(issue))
        page = issues["pageInfo"]
        if not page["hasNextPage"]:
            return targets
        after = page["endCursor"]


def read_project():
    after = None
    cards = {}
    while True:
        project = graphql(PROJECT, after=after)["user"]["projectV2"]
        if not project or not project["field"]:
            raise ValueError("Check access to SteelCrab project 15 and its Status field")
        for item in project["items"]["nodes"]:
            content = item["content"] or {}
            if content.get("repository", {}).get("nameWithOwner") == "SteelCrab/podbag":
                cards[content["id"]] = item
        page = project["items"]["pageInfo"]
        if not page["hasNextPage"]:
            return project["id"], project["field"], cards
        after = page["endCursor"]


def sync(issues, apply):
    targets = issues.copy()
    project, field, cards = read_project()
    options = {option["name"]: option["id"] for option in field["options"]}
    if not {TODO, ACTIVE, REVIEW, DONE} <= options.keys():
        raise ValueError("Unexpected Podbag Status options")
    for content_id, card in cards.items():
        content = card["content"]
        if card["isArchived"]:
            targets.pop(content_id, None)
        elif content.get("stateReason") == "COMPLETED" or content.get("state") == "MERGED":
            targets[content_id] = (content["number"], DONE)
        elif "reviews" in content and content["state"] == "OPEN":
            targets[content_id] = (content["number"], REVIEW if reviewed(content) else ACTIVE)

    changes = 0
    for content_id, (number, status) in targets.items():
        card = cards.get(content_id)
        option = options[status]
        if card and (card["fieldValueByName"] or {}).get("optionId") == option:
            continue
        changes += 1
        print(f"#{number} -> {status}")
        if not apply:
            continue
        if card:
            item = card["id"]
        else:
            result = graphql(ADD, project=project, content=content_id)
            item = result["addProjectV2ItemById"]["item"]["id"]
        graphql(UPDATE, project=project, item=item, field=field["id"], option=option)
    print("Applied" if apply else "Proposed", changes, "card changes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--apply", action="store_true")
    mode.add_argument("--issues-only", action="store_true", help="Preview without project access")
    args = parser.parse_args()
    issues = open_issues()
    print("Open issues", dict(Counter(status for _, status in issues.values())))
    if args.issues_only:
        for number, status in sorted(issues.values()):
            print(f"#{number} -> {status}")
    else:
        sync(issues, args.apply)


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, ValueError, OSError, subprocess.TimeoutExpired) as error:
        sys.exit(f"Project sync failed. {error}")
