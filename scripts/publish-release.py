#!/usr/bin/env python3
"""Makes the release of the current version on the Gitea server of `origin` and puts its packages there.

Usage: scripts/publish-release.py [--dry-run]
  --dry-run  only shows what would be sent

The text of a new release is the section of this version in CHANGELOG.md.

The tag v<version> has to be on the server already. Signs in with the login git keeps for it.
Without packages in dist/ the release has only its text; run again later, this adds them.
A release and files that are there already are left as they are.
"""

import argparse
import base64
import json
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP_NAME = "sipPhone"
PACKAGE_SUFFIXES = (".dmg", ".zip", ".tar.gz")
TIMEOUT_SECS = 600


def git(*args, text=None):
    result = subprocess.run(
        ["git", *args], cwd=ROOT, input=text, capture_output=True, text=True, check=False
    )
    if result.returncode != 0:
        sys.exit(f"git {args[0]} failed: {result.stderr.strip()}")
    return result.stdout


def version():
    found = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)
    return found.group(1) if found else sys.exit("no version in Cargo.toml")


def release_notes(number):
    """What CHANGELOG.md says about this version."""
    text = (ROOT / "CHANGELOG.md").read_text()
    found = re.search(rf"^## \[v{re.escape(number)}\][^\n]*\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    notes = found.group(1).strip() if found else ""
    return notes or sys.exit(f"CHANGELOG.md says nothing about {number}")


def packages(number):
    """The packages of this version."""
    return [
        path
        for path in sorted((ROOT / "dist").glob(f"{APP_NAME}-{number}-*"))
        if path.name.endswith(PACKAGE_SUFFIXES)
    ]


class Server:
    def __init__(self, remote):
        url = urllib.parse.urlsplit(remote.strip())
        if url.scheme != "https":
            sys.exit("origin has to be an https address")
        self.host = url.hostname + (f":{url.port}" if url.port else "")
        repo = url.path.strip("/").removesuffix(".git")
        self.releases = f"https://{self.host}/api/v1/repos/{repo}/releases"
        self.authorization = None

    def sign_in(self):
        answer = git("credential", "fill", text=f"protocol=https\nhost={self.host}\n\n")
        login = dict(line.split("=", 1) for line in answer.splitlines() if "=" in line)
        pair = f"{login['username']}:{login['password']}".encode()
        self.authorization = "Basic " + base64.b64encode(pair).decode()

    def call(self, address, body=None, kind="application/json"):
        headers = {"Authorization": self.authorization, "Content-Type": kind}
        request = urllib.request.Request(address, body, headers)
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECS) as answer:
            return json.load(answer)

    def release(self, tag, notes):
        try:
            return self.call(f"{self.releases}/tags/{tag}")
        except urllib.error.HTTPError as err:
            if err.code != 404:
                raise
        new = {"tag_name": tag, "name": f"{APP_NAME} {tag[1:]}", "body": notes}
        return self.call(self.releases, json.dumps(new).encode())

    def upload(self, release, path):
        name = urllib.parse.quote(path.name)
        address = f"{self.releases}/{release['id']}/assets?name={name}"
        self.call(address, path.read_bytes(), "application/octet-stream")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("--dry-run", action="store_true")
    options = parser.parse_args()

    tag = f"v{version()}"
    files = packages(tag[1:])
    notes = release_notes(tag[1:])
    server = Server(git("remote", "get-url", "origin"))
    if not git("ls-remote", "--tags", "origin", f"refs/tags/{tag}").strip():
        sys.exit(f"the tag {tag} is not on the server: push it first")

    print(f"{tag} on {server.host}:")
    for path in files:
        print(f"  {path.relative_to(ROOT)}  {path.stat().st_size / 1e6:.1f} MB")
    if not files:
        print("  no packages in dist/, only the text")
    print(f"\n{notes}\n")
    if options.dry_run:
        return
    if input("Send this? [y/N] ").strip().lower() != "y":
        sys.exit("nothing was sent")

    server.sign_in()
    release = server.release(tag, notes)
    there = {asset["name"] for asset in release.get("assets") or []}
    for path in files:
        if path.name in there:
            print(f"  already there: {path.name}")
            continue
        server.upload(release, path)
        print(f"  sent: {path.name}")
    print(release["html_url"])


if __name__ == "__main__":
    try:
        main()
    except urllib.error.HTTPError as err:
        sys.exit(f"the server answered {err.code} {err.reason}")
    except urllib.error.URLError as err:
        sys.exit(f"the server cannot be reached: {err.reason}")
