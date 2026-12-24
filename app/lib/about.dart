/// Which version this is, whose work is inside, and where to get help.
library;

import 'dart:convert' show Utf8Codec;
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/services.dart' show Clipboard, ClipboardData;
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'engine.dart';
import 'main.dart' show libraryFolder;
import 'session.dart';
import 'style.dart';
import 'version.dart';

const _project = 'https://github.com/eried/open-timelapser';

/// What helps with a report: the version, the computer, and the end of what was written down
/// when something went wrong.
String reportOf(String computer, File log) {
  var lines = const <String>[];
  try {
    // A crash can cut off its last letter.
    lines = log.readAsLinesSync(encoding: const Utf8Codec(allowMalformed: true));
  } on FileSystemException {
    // Nothing went wrong yet.
  }
  return ['Open Timelapser $appVersion', computer, if (lines.isNotEmpty) '', ...lines.skip(math.max(0, lines.length - 30))].join('\n');
}

class AboutWindow extends StatefulWidget {
  const AboutWindow(this.s, {super.key});
  final Session s;
  @override
  State<AboutWindow> createState() => _AboutWindowState();
}

class _AboutWindowState extends State<AboutWindow> {
  bool _copied = false;

  /// The system and the graphics card, as they help when something goes wrong. Nothing personal.
  late final String _computer = () {
    final system = switch (Platform.operatingSystem) {
      'macos' => 'macOS ',
      'android' => 'Android ',
      _ => '',
    };
    var card = '';
    try {
      final i = widget.s.engine.call('info') as Json;
      card = '\n${i['gpu']}, ${i['backend']}';
    } on EngineError {
      // Then only the system is known.
    }
    return '$system${Platform.operatingSystemVersion.replaceAll('"', '')}$card';
  }();

  void _copy() {
    Clipboard.setData(ClipboardData(text: reportOf(_computer, File('${libraryFolder()}${Platform.pathSeparator}log.txt'))));
    setState(() => _copied = true);
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: const Wordmark(size: 24),
    content: SizedBox(
      width: 400,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text('Version $appVersion', style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
          Quiet(_computer),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              SmallButton('Report a problem', () => openPage('$_project/issues')),
              SmallButton('Newer versions', () => openPage('$_project/releases')),
              SmallButton('Licences', () => showLicensePage(context: context, applicationName: 'Open Timelapser', applicationVersion: appVersion)),
              SmallButton(_copied ? 'Copied' : 'Copy details', _copy),
            ],
          ),
        ],
      ),
    ),
    actions: [TextButton(onPressed: () => Navigator.pop(context), child: const Text('Close'))],
  );
}
