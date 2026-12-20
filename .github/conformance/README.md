# Output compatibility

The status to require on PR heads is **cascii / output conformance**. The workflow job runs on the base revision. Only the commit status identifies the result for a specific candidate.

On open, reopen, synchronization or ready for review, the trusted workflow checks the current PR head. For a human-authored branch in this repository from an owner, member or collaborator, it dispatches the private suite on that exact SHA. A new push needs its own successful status. Intermediate commits keep their own results.

Forks, bots and unknown authors wait for review. The suite compiles and executes the submitted code next to private test data. Review the full revision, including build scripts, dependency changes and any code that runs during tests. Only approve code you trust with those files. In Actions, select **Output compatibility**, then **Run workflow** on **master**. Enter the PR number and the reviewed 40-character head SHA. A changed or closed PR cannot use this approval. Repeat for new commits. Re-run after a cancellation or infrastructure failure.

## Maintainer setup

Use the GitHub environment `output-compatibility` restricted to the branch `master` only. Store `OUTPUT_SUITE_ACTIONS` as an environment secret. Grant Actions read/write on just the suite repository. Do not grant contents or organization access. This permission can also read private run logs, so keep it out of PR jobs. Rotate it before expiry. The public workflow's built-in token posts the commit status.

The reporter loads its own trusted revision, uses the dispatch response's run ID, and accepts only success from that run. It never publishes private logs, summaries, run URLs or artifacts. Maintainers can inspect the associated workflow in the private repository. Do not execute candidate code in the reporting job.

Run `python3 -B .github/conformance/test_report.py` to test the reporter locally with simulated API responses.
