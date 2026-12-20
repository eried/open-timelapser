/// Finding timelapses: recent projects, a folder or a camera card.
library;

import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

String lengthOfNight(Json set) {
  final s = ((set['last_ms'] as int) - (set['first_ms'] as int)) ~/ 1000;
  final (h, m) = (s ~/ 3600, s % 3600 ~/ 60);
  if (h > 0) return '$h h $m min';
  return m > 0 ? '$m min' : '$s s';
}

String dayOf(Json set) {
  const months = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
  final t = DateTime.fromMillisecondsSinceEpoch(set['first_ms'] as int, isUtc: true);
  return '${t.day} ${months[t.month - 1]} ${t.year}, ${'${t.hour}'.padLeft(2, '0')}:${'${t.minute}'.padLeft(2, '0')}';
}

String thousands(int n) => '$n'.replaceAllMapped(RegExp(r'\B(?=(\d{3})+$)'), (_) => ',');

/// Drives with photos from a camera on them.
List<String> cards() {
  if (!Platform.isWindows) return const [];
  return [
    for (final c in 'DEFGHIJKLMNOPQRSTUVWXYZ'.split(''))
      if (Directory('$c:/DCIM').existsSync()) '$c:/DCIM',
  ];
}

class Home extends StatefulWidget {
  const Home(this.session, {super.key});
  final Session session;
  @override
  State<Home> createState() => _HomeState();
}

class _HomeState extends State<Home> {
  List<String> _cards = const [];
  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    if (!kIsWeb) _look();
  }

  void _look() {
    try {
      _cards = cards();
    } on FileSystemException {
      _cards = const [];
    }
  }

  Future<void> _pick() async {
    final d = await getDirectoryPath(confirmButtonText: 'Open');
    if (d != null) s.scan([d]);
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: s,
      builder: (context, _) => Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 1060),
          child: ListView(
            padding: const EdgeInsets.fromLTRB(28, 40, 28, 28),
            children: [
              const Text('OpenTimelapser', style: TextStyle(fontSize: 30, fontWeight: FontWeight.w600)),
              const SizedBox(height: 4),
              const Text('Open a folder of timelapse photos to begin.', style: TextStyle(color: Tone.fog, fontSize: 15)),
              const SizedBox(height: 20),
              Wrap(
                spacing: 10,
                runSpacing: 10,
                children: [
                  FilledButton.icon(onPressed: s.scanning ? null : _pick, icon: const Icon(Icons.folder_open, size: 18), label: const Text('Open folder')),
                  for (final c in _cards)
                    OutlinedButton.icon(
                      onPressed: s.scanning ? null : () => s.scan([c]),
                      icon: const Icon(Icons.sd_card_outlined, size: 18),
                      label: Text('Camera on ${c.substring(0, 2)}'),
                    ),
                  IconButton(
                    tooltip: 'Look for cameras again',
                    onPressed: () => setState(_look),
                    icon: const Icon(Icons.refresh, size: 18, color: Tone.fog),
                  ),
                ],
              ),
              if (s.scanning) ...[const SizedBox(height: 30), const LinearProgressIndicator(minHeight: 2), const Quiet('Looking for timelapses')],
              if (s.sets case final found?) ...[
                const SizedBox(height: 30),
                Text(
                  found.isEmpty ? 'No timelapses here' : '${found.length} ${found.length == 1 ? 'timelapse' : 'timelapses'} found',
                  style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w600),
                ),
                if (found.isEmpty) const Quiet('A timelapse is three or more photos taken at a steady pace. Try the folder that holds the JPG files.'),
                const SizedBox(height: 8),
                for (final f in found) _Found(s, f),
              ],
              if (s.projects.isNotEmpty) ...[
                const SizedBox(height: 34),
                const Text('Recent', style: TextStyle(fontSize: 17, fontWeight: FontWeight.w600)),
                const SizedBox(height: 10),
                Wrap(spacing: 14, runSpacing: 14, children: [for (final p in s.projects) _Recent(s, p)]),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _Found extends StatelessWidget {
  const _Found(this.s, this.set);
  final Session s;
  final Json set;

  @override
  Widget build(BuildContext context) {
    final strip = s.strips[set['id']] ?? const [];
    final card = set['card'] == true;
    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: Material(
        color: Tone.slate,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () => s.run('open', {'set': set['id']}),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                height: 78,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (var i = 0; i < 8; i++)
                      Expanded(
                        child: i < strip.length
                            ? Image.file(
                                File(strip[i]),
                                fit: BoxFit.cover,
                                gaplessPlayback: true,
                                errorBuilder: (_, _, _) => const ColoredBox(color: Tone.ridge),
                              )
                            : const ColoredBox(color: Tone.ridge),
                      ),
                  ],
                ),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(14, 10, 14, 12),
                child: Row(
                  children: [
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(dayOf(set), style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
                          const SizedBox(height: 2),
                          Text(
                            '${thousands(set['count'] as int)} photos over ${lengthOfNight(set)}, one every ${num_(set['interval']).round()} s. '
                            '${set['is_360'] == true ? '360' : 'Flat'}, ${set['width']} x ${set['height']}.',
                            style: quiet,
                          ),
                        ],
                      ),
                    ),
                    if (card) Text('Copies ${(num_(set['bytes']) / 1e9).toStringAsFixed(1)} GB to this computer', style: quiet),
                    const SizedBox(width: 14),
                    const Icon(Icons.arrow_forward, size: 18, color: Tone.fog),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Recent extends StatelessWidget {
  const _Recent(this.s, this.p);
  final Session s;
  final Json p;

  Future<void> _delete(BuildContext context) async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Remove this project?'),
        content: const Text('The edit and its previews go away for good. Your photos stay where they are.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Keep it')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Remove project')),
        ],
      ),
    );
    if (yes == true) {
      s.run('delete_project', {'id': p['id']});
      s.closeProject();
    }
  }

  @override
  Widget build(BuildContext context) => SizedBox(
    width: 238,
    child: Material(
      color: Tone.slate,
      borderRadius: BorderRadius.circular(7),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: () => s.run('open', {'project': p['id']}),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            AspectRatio(
              aspectRatio: 2,
              child: Image.file(
                File(p['thumb'] as String),
                fit: BoxFit.cover,
                errorBuilder: (_, _, _) => const ColoredBox(color: Tone.ridge),
              ),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 8, 4, 8),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          p['name'] as String,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                        Text('${thousands(p['count'] as int)} photos, ${dayOf(p).split(',').first}', style: quiet, overflow: TextOverflow.ellipsis),
                      ],
                    ),
                  ),
                  IconButton(
                    tooltip: 'Remove project',
                    onPressed: () => _delete(context),
                    icon: const Icon(Icons.close, size: 16, color: Tone.fog),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    ),
  );
}
