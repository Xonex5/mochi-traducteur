#!/usr/bin/env python3
"""Writes catalog.tsv, the list of the translation models the plugin downloads.

Firefox publishes its list for its own use. This keeps one version of each
model, with the size of the download and the SHA-256 of the file inside, so the
plugin never asks for the list and refuses a file that changed.

With a folder as argument, it also downloads every file into it, to host them
somewhere else: see HOST in src/firefox.rs.
"""

import json
import pathlib
import sys
import urllib.request

LIST = (
    "https://firefox.settings.services.mozilla.com"
    "/v1/buckets/main/collections/translations-models-v2/records"
)
FILES = "https://firefox-settings-attachments.cdn.mozilla.net/"
KINDS = ("model", "vocab", "srcvocab", "trgvocab")
# The engine reads this version of the format.
FORMAT = 3


def version(record):
    return [int(part) if part.isdigit() else -1 for part in record["version"].split(".")]


def wanted(record):
    """What Firefox gives everyone on a computer: not Android's smaller models,
    nor the ones only its test versions get."""
    condition = record.get("filter_expression") or ""
    everyone = condition in ("", "env.appinfo.OS != 'Android'")
    return everyone and record["fileType"] in KINDS and version(record)[0] == FORMAT


def main():
    with urllib.request.urlopen(LIST) as answer:
        records = json.load(answer)["data"]
    newest = {}
    for record in filter(wanted, records):
        place = (
            record["sourceLanguage"].lower(),
            record["targetLanguage"].lower(),
            record["fileType"],
        )
        if place not in newest or version(record) > version(newest[place]):
            newest[place] = record

    here = pathlib.Path(__file__).parent
    with open(here / "catalog.tsv", "w", encoding="utf-8") as catalog:
        for place, record in sorted(newest.items()):
            attachment = record["attachment"]
            file = attachment["location"].rsplit("/", 1)[1]
            row = (*place, attachment["size"], record["decompressedHash"], file)
            print(*row, sep="\t", file=catalog)
            if len(sys.argv) > 1:
                target = pathlib.Path(sys.argv[1]) / file
                if not target.exists():
                    urllib.request.urlretrieve(FILES + attachment["location"], target)


if __name__ == "__main__":
    main()
