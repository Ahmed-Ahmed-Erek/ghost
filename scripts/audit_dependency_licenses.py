#!/usr/bin/env python3
"""Build a best-effort dependency license inventory for Ghost.

Run after installing Rust dependencies and running flutter pub get:

    python3 scripts/audit_dependency_licenses.py
    python3 scripts/audit_dependency_licenses.py --strict

This inventory is not a legal opinion or release clearance. Native
Gradle/Maven and CocoaPods dependencies, platform SDKs, operating-system
components, fonts, images, icons, maps, generated code, and bundled assets
require separate platform-specific review.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
NOTICE_RE = re.compile(
    r'^(LICENSE|LICENCE|COPYING|NOTICE|PATENTS|COPYRIGHT)(?:[._-].*)?$',
    re.IGNORECASE,
)


def run_json(command: list[str], cwd: Path) -> dict[str, Any]:
    result = subprocess.run(
        command, cwd=cwd, check=True, text=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    value = json.loads(result.stdout)
    if not isinstance(value, dict):
        raise RuntimeError('Unexpected JSON response: ' + ' '.join(command))
    return value


def get_cargo_metadata() -> tuple[dict[str, Any], str, str | None]:
    base = [
        'cargo', 'metadata', '--format-version', '1', '--locked',
        '--manifest-path', str(ROOT / 'rust' / 'Cargo.toml'),
    ]
    try:
        return run_json(base + ['--all-features'], ROOT), 'all-features', None
    except (subprocess.CalledProcessError, FileNotFoundError, RuntimeError, json.JSONDecodeError) as first:
        try:
            data = run_json(base, ROOT)
            warning = (
                'Cargo metadata with all features failed; optional-feature '
                'dependencies may be missing from this report. First error: ' + str(first)
            )
            return data, 'default-resolved-features', warning
        except (subprocess.CalledProcessError, FileNotFoundError, RuntimeError, json.JSONDecodeError) as second:
            raise RuntimeError(
                'Unable to run cargo metadata. Check Rust installation and '
                'the locked dependency graph. ' + str(second)
            ) from second


def get_pub_dependencies() -> tuple[dict[str, Any], str]:
    commands = [
        ['flutter', 'pub', 'deps', '--json'],
        ['dart', 'pub', 'deps', '--json'],
    ]
    errors: list[str] = []
    for command in commands:
        try:
            return run_json(command, ROOT), ' '.join(command)
        except (subprocess.CalledProcessError, FileNotFoundError, RuntimeError, json.JSONDecodeError) as exc:
            errors.append(' '.join(command) + ': ' + str(exc))
    raise RuntimeError(
        'Unable to list Pub dependencies. Install Flutter or Dart, run '
        'flutter pub get, then retry. ' + ' | '.join(errors)
    )


def notice_files(package_dir: Path | None) -> list[Path]:
    if not package_dir or not package_dir.is_dir():
        return []
    found: list[Path] = []
    try:
        for item in package_dir.iterdir():
            if item.is_file() and NOTICE_RE.match(item.name):
                found.append(item)
        nested = package_dir / 'LICENSES'
        if nested.is_dir():
            found.extend(item for item in nested.rglob('*') if item.is_file())
    except OSError:
        return []
    return sorted(set(found))


def copy_notices(
    files: list[Path], output: Path, ecosystem: str, name: str, version: str
) -> list[str]:
    copied: list[str] = []
    target_root = output / 'licenses' / ecosystem / name / version
    for source in files:
        try:
            if source.parent.name.upper() == 'LICENSES':
                target = target_root / 'LICENSES' / source.name
            else:
                target = target_root / source.name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)
            copied.append(str(target.relative_to(output)))
        except OSError:
            continue
    return copied


def cargo_records(data: dict[str, Any], output: Path) -> list[dict[str, Any]]:
    packages = data.get('packages', [])
    resolve = data.get('resolve') or {}
    workspace_members = set(data.get('workspace_members', []))
    reachable = {
        node.get('id') for node in resolve.get('nodes', [])
        if isinstance(node, dict) and node.get('id')
    }
    records: list[dict[str, Any]] = []
    for item in packages:
        if not isinstance(item, dict):
            continue
        # Workspace crates are first-party project code, not third-party
        # dependencies. Keep the inventory focused on resolved dependencies.
        if item.get('id') in workspace_members:
            continue
        if reachable and item.get('id') not in reachable:
            continue
        name = str(item.get('name', 'unknown'))
        version = str(item.get('version', 'unknown'))
        manifest = Path(str(item.get('manifest_path', '')))
        package_dir = manifest.parent if manifest.name else None
        files = notice_files(package_dir)
        explicit = item.get('license_file')
        if explicit:
            explicit_path = Path(str(explicit))
            if not explicit_path.is_absolute() and package_dir:
                explicit_path = package_dir / explicit_path
            explicit_path = explicit_path.resolve()
            if explicit_path.is_file():
                files = sorted(set(files + [explicit_path]))

        declared_license = item.get('license')
        if declared_license:
            # Cargo packages occasionally use the legacy `MIT/Apache-2.0` spelling.
            if re.fullmatch(r'\s*[A-Za-z0-9.+-]+\s*/\s*[A-Za-z0-9.+-]+\s*', str(declared_license)):
                declared_license = re.sub(r'\s*/\s*', ' OR ', str(declared_license)).strip()
        license_expression = declared_license or classify_license_files(files)
        if not license_expression and any(
            path.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING'))
            and path.is_file()
            and path.read_text(encoding='utf-8', errors='replace').startswith(
                'GHOST PROPRIETARY SOFTWARE'
            )
            for path in files
        ):
            license_expression = 'LicenseRef-GHOST-Proprietary'

        records.append({
            'ecosystem': 'cargo',
            'name': name,
            'version': version,
            'license': license_expression or 'NOASSERTION',
            'license_file': explicit,
            'source': item.get('source') or 'workspace/path',
            'repository': item.get('repository'),
            'homepage': item.get('homepage'),
            'collected_license_files': copy_notices(files, output, 'cargo', name, version),
            'evidence': (
                'Cargo metadata plus exact local license/notice files'
                if declared_license or license_expression
                else 'Cargo metadata and local package source; license unresolved'
            ),
        })
    return records


def pub_cache_roots() -> list[Path]:
    roots: list[Path] = []
    if os.environ.get('PUB_CACHE'):
        roots.append(Path(os.environ['PUB_CACHE']).expanduser())
    roots.extend([
        Path.home() / '.pub-cache',
        Path.home() / 'AppData' / 'Local' / 'Pub' / 'Cache',
    ])
    return roots


def find_pub_package(name: str, version: str) -> Path | None:
    folder = name + '-' + version
    for root in pub_cache_roots():
        for host in ('hosted/pub.dev', 'hosted/pub.dartlang.org'):
            candidate = root / host / folder
            if candidate.is_dir():
                return candidate
    return None


def _license_candidate_files(files: list[Path]) -> list[Path]:
    pattern = re.compile(r'^(LICENSE|LICENCE|COPYING)(?:[._-].*)?$', re.IGNORECASE)
    return [path for path in files if pattern.match(path.name)]


def classify_license_text(text: str) -> str | None:
    """Identify a small, conservative set of common license texts.

    This is a classifier for inventory triage, not a substitute for human
    inspection. Unknown or non-standard text deliberately remains unresolved.
    """
    comment_stripped = []
    for line in text.casefold().splitlines():
        cleaned_line = re.sub(r'^\s*(?://|#|/\*+|\*+\s*/?)\s?', '', line)
        comment_stripped.append(cleaned_line)
    normalized = re.sub(r'\s+', ' ', ' '.join(comment_stripped)).strip()

    if 'mozilla public license' in normalized and 'version 2.0' in normalized:
        return 'MPL-2.0'
    if (
        'apache license' in normalized
        and 'version 2.0' in normalized
        and (
            'terms and conditions for use, reproduction, and distribution' in normalized
            or 'you may not use this file except in compliance with the license' in normalized
        )
    ):
        return 'Apache-2.0'
    if (
        'permission is hereby granted, free of charge, to any person obtaining a copy'
        in normalized
        and 'deal in the software without restriction' in normalized
        and 'the above copyright notice and this permission notice' in normalized
    ):
        return 'MIT'
    if (
        'permission to use, copy, modify, and/or distribute this software for any purpose'
        in normalized
        and 'provided "as is"' in normalized
    ):
        return 'ISC'
    if (
        'this is free and unencumbered software released into the public domain'
        in normalized
        or normalized.startswith('unlicense')
    ):
        return 'Unlicense'
    if 'bsd 3-clause' in normalized or (
        'redistributions of source code must retain the above copyright notice'
        in normalized
        and (
            'neither the name of' in normalized
            or 'neither the names of' in normalized
            or 'endorse or promote products' in normalized
        )
    ):
        return 'BSD-3-Clause'
    if 'bsd 2-clause' in normalized:
        return 'BSD-2-Clause'
    if (
        'redistributions of source code must retain the above copyright notice'
        in normalized
        and 'redistributions in binary form must reproduce the above copyright notice'
        in normalized
        and 'neither the name of' not in normalized
        and 'neither the names of' not in normalized
    ):
        return 'BSD-2-Clause'
    if (
        'zlib license' in normalized
        or (
            'this software is provided "as-is"' in normalized
            and 'altered source versions must be plainly marked as such' in normalized
        )
    ):
        return 'Zlib'
    return None


def classify_license_files(files: list[Path]) -> str | None:
    """Return a conservative SPDX expression from package LICENSE files."""
    candidates = _license_candidate_files(files)
    labels = {
        label
        for path in candidates
        if path.is_file()
        for label in [classify_license_text(path.read_text(encoding='utf-8', errors='replace'))]
        if label
    }
    if len(labels) == 1:
        return next(iter(labels))
    if labels == {'MIT', 'Apache-2.0'}:
        return 'MIT OR Apache-2.0'
    return None


def pub_records(data: dict[str, Any], output: Path) -> list[dict[str, Any]]:
    records: list[dict[str, Any]] = []
    for item in data.get('packages', []):
        if not isinstance(item, dict):
            continue
        name = str(item.get('name', 'unknown'))
        version = str(item.get('version', 'unknown'))
        source = str(item.get('source', 'unknown'))

        # pub deps --json includes the project's own root package. It is not a
        # third-party dependency and must not be counted as one.
        if source == 'root':
            continue

        if source == 'sdk' or name in {
            'flutter', 'sky_engine', 'flutter_driver', 'flutter_localizations',
            'flutter_test', 'flutter_web_plugins', 'fuchsia_remote_debug_protocol',
            'integration_test',
        }:
            records.append({
                'ecosystem': 'flutter-sdk',
                'name': name,
                'version': version,
                'license': 'SDK-LICENSE-REVIEW-REQUIRED',
                'source': source,
                'collected_license_files': [],
                'evidence': (
                    'Flutter/Dart SDK package; inspect the exact installed SDK '
                    'LICENSE and bundled third-party notices separately'
                ),
            })
            continue

        package_dir = find_pub_package(name, version)
        files = notice_files(package_dir)
        expression = classify_license_files(files)
        records.append({
            'ecosystem': 'pub',
            'name': name,
            'version': version,
            'license': expression or 'NOASSERTION',
            'source': source,
            'cached_package_directory': str(package_dir) if package_dir else None,
            'collected_license_files': copy_notices(files, output, 'pub', name, version),
            'evidence': (
                'License classification from the exact resolved package archive; '
                'copied LICENSE/NOTICE files are retained in the audit artifact'
                if expression and package_dir
                else 'Exact package source inspected; license text is absent or non-standard'
            ),
        })
    return records


def write_reports(
    output: Path,
    cargo: list[dict[str, Any]],
    pub: list[dict[str, Any]],
    feature_mode: str,
    feature_warning: str | None,
    pub_command: str,
) -> tuple[int, int]:
    output.mkdir(parents=True, exist_ok=True)
    records = sorted(
        cargo + pub,
        key=lambda row: (row['ecosystem'], row['name'], row['version']),
    )
    unresolved = [
        row for row in records
        if row['license'] in {'NOASSERTION', 'SDK-LICENSE-REVIEW-REQUIRED'}
    ]
    no_text = [row for row in records if not row.get('collected_license_files')]
    report = {
        'generated_at': datetime.now(timezone.utc).isoformat(),
        'project': 'Ghost',
        'scope': (
            'Resolved Cargo and Pub packages. Android/Gradle, iOS/CocoaPods, '
            'native SDKs, operating-system components, and assets need separate review.'
        ),
        'cargo_feature_mode': feature_mode,
        'cargo_feature_warning': feature_warning,
        'pub_command': pub_command,
        'packages': records,
        'strict_blockers': {
            'unresolved_or_sdk_only': [
                {
                    'ecosystem': row['ecosystem'],
                    'name': row['name'],
                    'version': row['version'],
                    'license': row['license'],
                }
                for row in unresolved
            ],
            'packages_without_collected_notice_files': [
                {
                    'ecosystem': row['ecosystem'],
                    'name': row['name'],
                    'version': row['version'],
                    'license': row['license'],
                }
                for row in no_text
            ],
            'cargo_all_features_fallback_used': bool(feature_warning),
            'platform_native_dependencies_reviewed': False,
            'assets_provenance_reviewed': False,
            'human_license_compatibility_reviewed': False,
        },
    }
    (output / 'dependency-license-audit.json').write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + '\n',
        encoding='utf-8',
    )
    lines = [
        '# Generated Dependency License Audit',
        '',
        '- Generated: ' + report['generated_at'],
        '- Cargo packages: ' + str(len(cargo)) + ' (' + feature_mode + ')',
        '- Pub packages: ' + str(len(pub)),
        '- Unresolved or SDK-only license entries: ' + str(len(unresolved)),
        '- Packages without locally collected license/notice files: ' + str(len(no_text)),
        '- Cargo all-features fallback used: ' + ('yes' if feature_warning else 'no'),
        '- Platform-native dependencies reviewed by this script: no',
        '- Bundled asset provenance reviewed by this script: no',
        '- Human license compatibility review performed by this script: no',
        '',
        '> Inventory aid only; not a legal opinion or release clearance.',
        '> Review license expressions, required notices, native SDKs, and assets.',
        '',
    ]
    if feature_warning:
        lines.extend(['## Cargo feature warning', '', feature_warning, ''])
    lines.extend([
        '## Package inventory',
        '',
        '| Ecosystem | Package | Version | Declared license | Notice files collected |',
        '|---|---|---:|---|---:|',
    ])
    for row in records:
        values = [
            str(row['ecosystem']),
            str(row['name']),
            str(row['version']),
            str(row['license']),
            str(len(row.get('collected_license_files', []))),
        ]
        values = [value.replace('|', '\\|').replace('\n', ' ') for value in values]
        lines.append('| ' + ' | '.join(values) + ' |')
    (output / 'dependency-license-audit.md').write_text(
        '\n'.join(lines) + '\n', encoding='utf-8'
    )
    return len(unresolved), len(no_text)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        '--output-dir',
        default=str(ROOT / 'build' / 'license-audit'),
        help='Output directory (default: build/license-audit)',
    )
    parser.add_argument(
        '--strict',
        action='store_true',
        help=(
            'Return failure if any package license is unresolved, any local '
            'license/notice text is missing, or Cargo had to fall back from '
            '--all-features. This still does not clear native platform '
            'dependencies or bundled assets.'
        ),
    )
    args = parser.parse_args()
    output = Path(args.output_dir).expanduser().resolve()
    try:
        cargo_data, feature_mode, feature_warning = get_cargo_metadata()
        pub_data, pub_command = get_pub_dependencies()
        cargo = cargo_records(cargo_data, output)
        pub = pub_records(pub_data, output)
    except (
        RuntimeError, subprocess.CalledProcessError, FileNotFoundError,
        json.JSONDecodeError,
    ) as exc:
        print('ERROR: ' + str(exc), file=sys.stderr)
        return 2

    unresolved, no_text = write_reports(
        output, cargo, pub, feature_mode, feature_warning, pub_command
    )
    print('Cargo package entries: ' + str(len(cargo)))
    print('Pub package entries: ' + str(len(pub)))
    print('Unresolved or SDK-only license entries: ' + str(unresolved))
    print('Packages without collected notice files: ' + str(no_text))
    print('Reports written to: ' + str(output))
    if args.strict and (unresolved or no_text or feature_warning):
        print(
            'STRICT FAILURE: manual review is required for every unresolved '
            'license, every package without collected license/notice text, '
            'and any Cargo feature-resolution fallback.',
            file=sys.stderr,
        )
        return 1
    if args.strict:
        print(
            'PACKAGE-LEVEL STRICT CHECK PASSED. This is NOT release clearance: '
            'native platform dependencies, SDKs, OS components, assets, copied '
            'source, and human license compatibility review remain outside this script.',
            file=sys.stderr,
        )
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
