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
import time
import urllib.error
import urllib.parse
import urllib.request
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
    reachable = {
        node.get('id') for node in resolve.get('nodes', [])
        if isinstance(node, dict) and node.get('id')
    }
    records: list[dict[str, Any]] = []
    for item in packages:
        if not isinstance(item, dict):
            continue
        if reachable and item.get('id') not in reachable:
            continue
        name = str(item.get('name', 'unknown'))
        version = str(item.get('version', 'unknown'))
        manifest = Path(str(item.get('manifest_path', '')))
        package_dir = manifest.parent if manifest.name else None
        files = notice_files(package_dir)
        explicit = item.get('license_file')
        if explicit and package_dir:
            path = (package_dir / str(explicit)).resolve()
            if path.is_file():
                files = sorted(set(files + [path]))
        records.append({
            'ecosystem': 'cargo',
            'name': name,
            'version': version,
            'license': item.get('license') or 'NOASSERTION',
            'license_file': explicit,
            'source': item.get('source') or 'workspace/path',
            'repository': item.get('repository'),
            'homepage': item.get('homepage'),
            'collected_license_files': copy_notices(files, output, 'cargo', name, version),
            'evidence': 'Cargo metadata and locally available crate source',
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


def pub_license(name: str, version: str) -> tuple[str | None, str | None]:
    package = urllib.parse.quote(name, safe='')
    release = urllib.parse.quote(version, safe='')
    url = 'https://pub.dev/api/packages/' + package + '/versions/' + release
    request = urllib.request.Request(
        url, headers={'User-Agent': 'Ghost-Dependency-License-Audit/1.0'}
    )
    for attempt in range(3):
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                data = json.load(response)
            return (data.get('pubspec') or {}).get('license'), url
        except (
            urllib.error.URLError, urllib.error.HTTPError, TimeoutError,
            json.JSONDecodeError,
        ) as exc:
            if attempt == 2:
                return None, url + ' (lookup failed: ' + str(exc) + ')'
            time.sleep(attempt + 1)
    return None, None


def pub_records(data: dict[str, Any], output: Path) -> list[dict[str, Any]]:
    records: list[dict[str, Any]] = []
    for item in data.get('packages', []):
        if not isinstance(item, dict):
            continue
        name = str(item.get('name', 'unknown'))
        version = str(item.get('version', 'unknown'))
        source = str(item.get('source', 'unknown'))
        if source == 'sdk' or name in {'flutter', 'sky_engine'}:
            records.append({
                'ecosystem': 'flutter-sdk',
                'name': name,
                'version': version,
                'license': 'SDK-LICENSE-REVIEW-REQUIRED',
                'source': source,
                'collected_license_files': [],
                'evidence': 'Review the installed Flutter/Dart SDK notices separately',
            })
            continue
        expression, evidence_url = pub_license(name, version)
        package_dir = find_pub_package(name, version)
        files = notice_files(package_dir)
        records.append({
            'ecosystem': 'pub',
            'name': name,
            'version': version,
            'license': expression or 'NOASSERTION',
            'source': source,
            'metadata_url': evidence_url,
            'cached_package_directory': str(package_dir) if package_dir else None,
            'collected_license_files': copy_notices(files, output, 'pub', name, version),
            'evidence': (
                'Exact pub.dev release metadata and local package source'
                if expression and package_dir
                else 'Partial evidence; inspect the exact resolved package archive'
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
