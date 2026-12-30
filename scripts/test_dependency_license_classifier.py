#!/usr/bin/env python3
"""Regression tests for the conservative dependency-license classifier."""

from pathlib import Path
import tempfile

from audit_dependency_licenses import cargo_records, classify_license_files, classify_license_text


MIT = """
MIT License
Copyright (c) Example
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:
The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.
THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND.
"""

APACHE = """
                                 Apache License
                           Version 2.0, January 2004
TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION
You may not use this file except in compliance with the License.
"""

BSD3 = """
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:
1. Redistributions of source code must retain the above copyright notice.
2. Redistributions in binary form must reproduce the above copyright notice.
3. Neither the name of the copyright holder nor the names of contributors
   may be used to endorse or promote products derived from this software.
"""

BSD2 = """
BSD 2-Clause License
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:
1. Redistributions of source code must retain the above copyright notice.
2. Redistributions in binary form must reproduce the above copyright notice.
"""

MPL = "Mozilla Public License Version 2.0"
ISC = """
Permission to use, copy, modify, and/or distribute this software for any purpose
with or without fee is hereby granted, provided that the above copyright notice
and this permission notice appear in all copies.
THE SOFTWARE IS PROVIDED "AS IS".
"""
UNLICENSE = "This is free and unencumbered software released into the public domain."


def main() -> None:
    cases = [
        (MIT, "MIT"),
        (APACHE, "Apache-2.0"),
        (BSD3, "BSD-3-Clause"),
        (BSD2, "BSD-2-Clause"),
        (MPL, "MPL-2.0"),
        (ISC, "ISC"),
        (UNLICENSE, "Unlicense"),
        ("GHOST PROPRIETARY SOFTWARE", None),
    ]
    for source, expected in cases:
        actual = classify_license_text(source)
        if actual != expected:
            raise AssertionError(f"Expected {expected!r}, received {actual!r}")

    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "LICENSE").write_text(MIT, encoding="utf-8")
        (root / "NOTICE").write_text(APACHE, encoding="utf-8")
        actual = classify_license_files([root / "LICENSE", root / "NOTICE"])
        if actual != "MIT":
            raise AssertionError(f"NOTICE must not override package LICENSE: {actual!r}")

        (root / "LICENSE-APACHE").write_text(APACHE, encoding="utf-8")
        (root / "LICENSE-MIT").write_text(MIT, encoding="utf-8")
        actual = classify_license_files([root / "LICENSE-APACHE", root / "LICENSE-MIT"])
        if actual != "MIT OR Apache-2.0":
            raise AssertionError(f"Expected dual license expression, received {actual!r}")

    # Cargo metadata includes workspace members as resolved packages. They are
    # first-party code, not third-party dependencies, and must not pollute the
    # dependency inventory or create false unresolved-license blockers.
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        package_dir = root / "registry" / "third_party"
        package_dir.mkdir(parents=True)
        (package_dir / "Cargo.toml").write_text("[package]\\nname='third_party'\\n", encoding="utf-8")
        (package_dir / "LICENSE").write_text(MIT, encoding="utf-8")
        metadata = {
            "workspace_members": ["workspace-id"],
            "packages": [
                {
                    "id": "workspace-id",
                    "name": "ghost_core",
                    "version": "1.0.0",
                    "manifest_path": str(root / "Cargo.toml"),
                    "license": None,
                },
                {
                    "id": "registry-id",
                    "name": "third_party",
                    "version": "2.0.0",
                    "manifest_path": str(package_dir / "Cargo.toml"),
                    "license": None,
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                },
            ],
            "resolve": {
                "nodes": [{"id": "workspace-id"}, {"id": "registry-id"}]
            },
        }
        records = cargo_records(metadata, root / "report")
        names = [record["name"] for record in records]
        if names != ["third_party"]:
            raise AssertionError(f"Workspace crate leaked into dependency inventory: {names!r}")
        if records[0]["license"] != "MIT":
            raise AssertionError(f"Expected third-party MIT license, received {records[0]['license']!r}")

    print("License classifier regression tests passed.")


if __name__ == "__main__":
    main()
