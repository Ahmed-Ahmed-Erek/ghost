import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

class ThirdPartyNoticesScreen extends StatelessWidget {
  const ThirdPartyNoticesScreen({super.key});

  static const _documents = <_NoticeDocument>[
    _NoticeDocument(
      title: 'GHOST — Limited Personal End-User License',
      subtitle: 'Proprietary terms for the official application',
      assetPath: 'LICENSE',
    ),
    _NoticeDocument(
      title: 'Third-party notices and license register',
      subtitle: 'Dependency inventory and compliance notes',
      assetPath: 'THIRD_PARTY_NOTICES.md',
    ),
    _NoticeDocument(
      title: 'OpenMLS — MIT License',
      subtitle: 'License text for OpenMLS components',
      assetPath: 'third_party_licenses/OPENMLS_MIT.txt',
    ),
    _NoticeDocument(
      title: 'rusqlite / libsqlite3-sys — MIT License',
      subtitle: 'License text for the Rust SQLite bindings',
      assetPath: 'third_party_licenses/RUSQLITE_LIBSQLITE3_SYS_MIT.txt',
    ),
    _NoticeDocument(
      title: 'Material UI — BSD-3-Clause',
      subtitle: 'Official Flutter Material UI package license',
      assetPath: 'third_party_licenses/MATERIAL_UI_BSD_3_CLAUSE.txt',
    ),
    _NoticeDocument(
      title: 'Cupertino UI — BSD-3-Clause and bundled notices',
      subtitle: 'Official Flutter Cupertino UI and included third-party notices',
      assetPath: 'third_party_licenses/CUPERTINO_UI_BSD_3_CLAUSE_AND_LIQUID_GLASS_MIT.txt',
    ),
    _NoticeDocument(
      title: 'SQLCipher Community Edition — BSD-style License',
      subtitle: 'Included conditionally; verify the shipped build first',
      assetPath: 'third_party_licenses/SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt',
    ),
  ];

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Third-party licenses')),
      body: ListView(
        padding: const EdgeInsets.symmetric(vertical: 8),
        children: [
          const Padding(
            padding: EdgeInsets.fromLTRB(16, 12, 16, 8),
            child: Text(
              'These notices apply only to the components identified in each '
              'document and to the extent those components are included in '
              'the build you use. Each third-party component remains under '
              'its own license. The Flutter / Dart package license page uses '
              'the notices collected by Flutter for this build. The selected '
              'documents below add project-specific notices, but this screen '
              'does not yet include every Rust crate, native SDK, platform '
              'library, or bundled asset. The register remains preliminary. '
              'Opening the GHOST license here does not record acceptance of its terms.',
            ),
          ),
          const Divider(),
          ListTile(
            leading: const Icon(Icons.list_alt),
            title: const Text('Flutter / Dart package licenses'),
            subtitle: const Text(
              'License files collected by Flutter for the resolved packages in this build',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => showLicensePage(
              context: context,
              applicationName: 'GHOST',
              applicationVersion: '1.0.0+1',
              applicationLegalese:
                  'GHOST is proprietary. Third-party components remain under their own licenses.',
            ),
          ),
          const Divider(),
          for (final document in _documents)
            ListTile(
              leading: const Icon(Icons.description_outlined),
              title: Text(document.title),
              subtitle: Text(document.subtitle),
              trailing: const Icon(Icons.chevron_right),
              onTap: () => Navigator.of(context).push(
                MaterialPageRoute<void>(
                  builder: (_) => _NoticeDocumentScreen(document: document),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _NoticeDocument {
  const _NoticeDocument({
    required this.title,
    required this.subtitle,
    required this.assetPath,
  });

  final String title;
  final String subtitle;
  final String assetPath;
}

class _NoticeDocumentScreen extends StatelessWidget {
  const _NoticeDocumentScreen({required this.document});

  final _NoticeDocument document;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: Text(document.title)),
      body: FutureBuilder<String>(
        future: rootBundle.loadString(document.assetPath),
        builder: (context, snapshot) {
          if (snapshot.connectionState != ConnectionState.done) {
            return const Center(child: CircularProgressIndicator());
          }
          if (snapshot.hasError || !snapshot.hasData) {
            return const Center(
              child: Padding(
                padding: EdgeInsets.all(24),
                child: Text('This notice could not be loaded.'),
              ),
            );
          }
          return SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: SelectableText(
              snapshot.data!,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    fontFamily: 'monospace',
                    height: 1.45,
                  ),
            ),
          );
        },
      ),
    );
  }
}
