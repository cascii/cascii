import os
import subprocess
import unittest
from unittest.mock import patch

import report

SHA = "a" * 40
EVENT = {"number": 45, "pull_request": {"head": {"sha": SHA}}, "sender": {"type": "User"}}
PR = {"state": "open", "author_association": "MEMBER", "user": {"type": "User"},
      "head": {"sha": SHA, "repo": {"full_name": "cascii/cascii"}}}
RUN = {"id": 789, "status": "completed", "conclusion": "success", "head_branch": "master",
       "event": "workflow_dispatch", "path": ".github/workflows/conformance.yml"}


class ReportTests(unittest.TestCase):
    def setUp(self):
        self.pr = PR
        self.runs = [RUN]
        self.posts = []
        self.requests = []
        for mock in [patch.object(report, "api", self.api), patch("time.sleep")]:
            mock.start()
            self.addCleanup(mock.stop)

    def api(self, path, body=None):
        if path == f"{report.PUBLIC}/pulls/45":
            return self.pr
        if path == f"{report.PUBLIC}/statuses/{SHA}":
            self.assertEqual(set(body), {"context", "state", "description"})
            self.assertEqual(body["context"], report.CONTEXT)
            self.posts.append(body["state"])
        elif path == f"{report.PRIVATE}/workflows/conformance.yml/dispatches":
            self.requests.append(body)
            return {"workflow_run_id": 789}
        else:
            self.assertEqual(path, f"{report.PRIVATE}/runs/789")
            return self.runs.pop(0)

    def test_exact_run_and_status(self):
        self.runs.insert(0, dict(RUN, status="queued", conclusion=None))
        report.report(EVENT, False)
        self.assertEqual(self.requests, [{"ref": "master", "inputs": {"candidate": SHA}}])
        self.assertEqual(self.posts, ["pending", "success"])

    def test_forks_and_bots_wait_for_review(self):
        for pr in [dict(PR, head={"sha": SHA, "repo": {"full_name": "fork/repo"}}),
                   dict(PR, user={"type": "Bot"}), dict(PR, author_association="NONE")]:
            self.pr = pr
            report.report(EVENT, False)
        report.report(dict(EVENT, sender={"type": "Bot"}), False)
        self.assertEqual(self.requests, [])
        self.assertEqual(self.posts, ["pending"] * 4)
        report.report({"inputs": {"pr": "45", "sha": SHA}, "sender": {"type": "User"}}, True)
        self.assertEqual(self.posts[-1], "success")

    def test_stale_or_invalid_revision_cannot_dispatch(self):
        self.pr = dict(PR, head={"sha": "b" * 40})
        report.report(EVENT, False)
        for sha in [SHA, "main", SHA + "\n"]:
            with self.assertRaises(report.CheckError):
                report.report({"inputs": {"pr": "45", "sha": sha}}, True)
        self.assertFalse(self.posts or self.requests)

    def test_bad_run_cannot_pass(self):
        for run, state in [(dict(RUN, id=1), "error"), (dict(RUN, conclusion="failure"), "failure"),
                           (dict(RUN, conclusion="cancelled"), "error"),
                           (dict(RUN, conclusion="skipped"), "error")]:
            self.runs = [run]
            with self.assertRaises(report.CheckError):
                report.report(EVENT, False)
            self.assertEqual(self.posts[-2:], ["pending", state])

    def test_timeout_marks_error(self):
        with patch("time.monotonic", side_effect=[0, 3600]), self.assertRaises(report.CheckError):
            report.report(EVENT, False)
        self.assertEqual(self.posts, ["pending", "error"])


class TransportTests(unittest.TestCase):
    @patch.dict(os.environ, PUBLIC_TOKEN="public-only", SUITE_TOKEN="private-only")
    @patch("subprocess.run")
    def test_separate_permissions_and_sanitized_errors(self, run):
        run.return_value.stdout = "{}"
        for path, token in [(report.PUBLIC + "/pulls/45", "public-only"),
                            (report.PRIVATE + "/runs/1", "private-only")]:
            report.api(path)
            self.assertEqual(run.call_args.kwargs["env"]["GH_TOKEN"], token)
            self.assertNotIn("SUITE_TOKEN", run.call_args.kwargs["env"])
            self.assertNotIn("PUBLIC_TOKEN", run.call_args.kwargs["env"])
        run.reset_mock()
        run.side_effect = subprocess.CalledProcessError(1, ["private-diagnostic"])
        with self.assertRaises(report.CheckError) as failure:
            report.api(report.PRIVATE + "/dispatches", {"ref": "master"})
        self.assertNotIn("private-diagnostic", str(failure.exception))
        self.assertEqual(run.call_count, 1)


if __name__ == "__main__":
    unittest.main()
