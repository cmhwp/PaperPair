"""One-click connectivity and real review, through the authenticated non-demo host."""

from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import shutil
import tempfile
import time

import requests
from e2e import BASE, OLD, host


def run():
    with tempfile.TemporaryDirectory(prefix="paperpair-matrix-") as tmp:
        project = Path(tmp) / "paper"
        shutil.copytree(
            BASE / "fixtures/sample-paper",
            project,
            ignore=shutil.ignore_patterns("host.lock"),
        )
        with host(project, demo=False) as url:
            base, ticket = url.split("/#ticket=")
            session = requests.Session()
            session.trust_env = False  # Only this loopback HTTP client; providers inherit their own proxy.
            session.post(
                base + "/api/session", json={"ticket": ticket}, timeout=5
            ).raise_for_status()

            def api(op, **kwargs):
                res = session.post(
                    base + "/api/action", json=dict(op=op, **kwargs), timeout=300
                )
                res.raise_for_status()
                return res.json()

            installed = [x["id"] for x in api("agent.list")["agents"] if x["installed"]]
            target = next(r for r in api("snapshot")["rows"] if r["source"] == OLD)

            def check(provider):
                probe = api("agent.probe", id=provider)
                submitted = api(
                    "review",
                    provider=provider,
                    sentenceId=target["sentenceId"],
                    revision=target["revision"],
                    instruction="把准确率放在句首，保留两个原始数值",
                )
                end = time.monotonic() + 180
                while time.monotonic() < end:
                    job = api("job", jobId=submitted["jobId"])
                    if job["status"] != "running":
                        break
                    time.sleep(0.4)
                review = {"jobId": submitted["jobId"], "status": job["status"]}
                if job["status"] == "ready":
                    p = job["proposal"]
                    assert (
                        p["reply"]["kind"] == "replacement"
                        and p["target"]["source"] == OLD
                        and not p["risks"]
                    )
                    review["proposalId"] = p["id"]
                else:
                    review["detail"] = job.get("error")
                print(
                    json.dumps(
                        {"id": provider, "probe": probe, "review": review},
                        ensure_ascii=True,
                    ),
                    flush=True,
                )
                assert all(
                    probe["checks"][v]
                    for v in ("fileDenied", "directoryDenied", "scratchWritable")
                )

            with ThreadPoolExecutor(3) as pool:
                list(pool.map(check, installed))


if __name__ == "__main__":
    run()
