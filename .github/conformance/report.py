"""Dispatch a single private test run and post only its outcome on the PR head."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

PUBLIC = "repos/cascii/cascii"
PRIVATE = "repos/cascii/test-lib/actions"
CONTEXT = "cascii / output conformance"


class CheckError(Exception):
    """Only fixed, public-safe messages belong in this exception."""


def api(path, body=None):
    private = path.startswith(PRIVATE + "/")
    token = os.environ.get("SUITE_TOKEN" if private else "PUBLIC_TOKEN")
    if not token:
        raise CheckError("Output check is not configured.")
    # No private response bodies, run URLs or CLI diagnostics in public logs.
    args = ["gh", "api", path, "-H", "X-GitHub-Api-Version: 2026-03-10"]
    if body is not None:
        args += ["--method", "POST", "--input", "-"]
    for attempt in range(3):
        try:
            result = subprocess.run(
                args, input=json.dumps(body) if body is not None else None,
                env={"PATH": os.environ["PATH"], "HOME": os.environ["HOME"], "GH_TOKEN": token},
                capture_output=True, text=True, timeout=30, check=True,
            )
            return json.loads(result.stdout)
        except (OSError, ValueError, subprocess.SubprocessError):
            # Do not repeat an ambiguous dispatch.
            if body is not None or attempt == 2:
                raise CheckError("Could not communicate with GitHub Actions.") from None
            time.sleep(2 ** attempt)


def run_suite(sha):
    dispatch = api(f"{PRIVATE}/workflows/conformance.yml/dispatches",
                   {"ref": "master", "inputs": {"candidate": sha}})
    run_id = dispatch.get("workflow_run_id")
    if type(run_id) is not int or run_id < 1:
        raise CheckError("No workflow run was confirmed.")
    deadline = time.monotonic() + 48 * 60
    while time.monotonic() < deadline:
        time.sleep(15)
        run = api(f"{PRIVATE}/runs/{run_id}")
        if (run.get("id") != run_id or run.get("event") != "workflow_dispatch"
                or run.get("head_branch") != "master"
                or run.get("path") != ".github/workflows/conformance.yml"):
            raise CheckError("Could not verify the dispatched workflow.")
        if run.get("status") == "completed":
            return run.get("conclusion")
    raise CheckError("Output check timed out.")


def report(event, manual):
    if manual:
        number, sha = event["inputs"]["pr"], event["inputs"]["sha"]
    else:
        number, sha = str(event["number"]), event["pull_request"]["head"]["sha"]
    if not re.fullmatch(r"[1-9][0-9]*", number) or not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise CheckError("Expected a PR number and a full commit SHA.")
    pr = api(f"{PUBLIC}/pulls/{number}")
    if pr["state"] != "open" or pr["head"]["sha"] != sha:
        if manual:
            raise CheckError("The reviewed SHA must match the current open PR.")
        print("PR closed or superseded.")
        return

    def status(state, message):
        api(f"{PUBLIC}/statuses/{sha}",
            {"context": CONTEXT, "state": state, "description": message})

    # Candidate Rust code executes alongside private fixtures. Require explicit
    # review for external code, including bot-generated dependency changes.
    trusted = (
        (pr["head"]["repo"] or {}).get("full_name") == "cascii/cascii"
        and pr["author_association"] in {"OWNER", "MEMBER", "COLLABORATOR"}
        and pr["user"]["type"] == "User" and event["sender"]["type"] == "User"
    )
    if not manual and not trusted:
        status("pending", "Maintainer review required for this exact commit.")
        print("Waiting for maintainer dispatch after review.")
        return
    status("pending", "Checking output compatibility.")
    try:
        conclusion = run_suite(sha)
    except Exception:
        status("error", "Could not complete the output check. Re-run after checking CI.")
        raise
    if conclusion == "success":
        status("success", "Output conformance passed.")
        print("Output conformance passed.")
    elif conclusion == "failure":
        status("failure", "Output conformance failed. Contact a maintainer for details.")
        raise CheckError("Output conformance failed.")
    else:
        status("error", "Output check did not complete successfully.")
        raise CheckError("Output check did not complete successfully.")


if __name__ == "__main__":
    try:
        report(json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text()),
               os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch")
    except CheckError as error:
        sys.exit(str(error))
    except Exception:
        sys.exit("Unexpected response while checking output compatibility.")
