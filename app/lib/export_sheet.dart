/// Choosing what to export and watching it happen.
library;

import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

const presets = <String, (String, String)>{
  'vertical': ('Vertical 9:16', 'For Instagram and phones. 1080 x 1920.'),
  'flat': ('Flat 16:9', '1920 x 1080.'),
  'flat4k': ('Flat 16:9 in 4K', '3840 x 2160.'),
  'planet': ('Tiny planet', 'Square, 1080 x 1080.'),
  'full360': ('Full 360', 'Steady and clean, not framed. For reframing later in another app.'),
};

/// Where videos go unless the user picks another place.
String defaultFolder() {
  if (Platform.environment['OTL_EXPORTS'] case final set? when set.isNotEmpty) return set;
  final home = Platform.environment['USERPROFILE'] ?? Platform.environment['HOME'];
  if (home == null) return Directory.systemTemp.path;
  final v = Directory('$home${Platform.pathSeparator}Videos');
  return v.existsSync() ? v.path : home;
}

class ExportSheet extends StatefulWidget {
  const ExportSheet(this.s, {super.key});
  final Session s;
  @override
  State<ExportSheet> createState() => _ExportSheetState();
}

class _ExportSheetState extends State<ExportSheet> {
  static Set<String> _chosen = {'vertical'};
  static String? _folder;
  Session get s => widget.s;

  @override
  void initState() {
    super.initState();
    _folder ??= defaultFolder();
    if (!s.model!.is360) _chosen = _chosen.difference({'planet', 'full360'});
    // Results of an earlier export are old news.
    if (!s.export.value.running) s.export.value = const ExportState();
  }

  Future<void> _pick() async {
    final d = await getDirectoryPath(initialDirectory: _folder, confirmButtonText: 'Save here');
    if (d != null && mounted) setState(() => _folder = d);
  }

  @override
  Widget build(BuildContext context) => Dialog(
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 470),
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(22),
        child: ValueListenableBuilder(
          valueListenable: s.export,
          builder: (context, e, _) => e.running || e.done.isNotEmpty || e.failed.isNotEmpty || e.cancelled
              ? _progress(context, e)
              : ListenableBuilder(listenable: s, builder: (context, _) => _choose(context)),
        ),
      ),
    ),
  );

  Widget _choose(BuildContext context) {
    final m = s.model;
    if (m == null) return const SizedBox();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        const Text('Export', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
        Quiet('${clock(m.duration)} long, from photos ${m.from + 1} to ${m.to}.'),
        const SizedBox(height: 8),
        for (final p in presets.entries)
          if (m.is360 || (p.key != 'planet' && p.key != 'full360'))
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              dense: true,
              value: _chosen.contains(p.key),
              onChanged: (v) => setState(() => v! ? _chosen.add(p.key) : _chosen.remove(p.key)),
              title: Text(p.value.$1, style: const TextStyle(fontSize: 14)),
              subtitle: Text(p.value.$2, style: quiet),
            ),
        const SizedBox(height: 8),
        Row(
          children: [
            Expanded(
              child: Text('Save in $_folder', style: quiet, overflow: TextOverflow.ellipsis),
            ),
            TextButton(onPressed: _pick, child: const Text('Change')),
          ],
        ),
        if (m.review.isNotEmpty)
          Container(
            margin: const EdgeInsets.only(top: 8),
            padding: const EdgeInsets.fromLTRB(12, 6, 6, 6),
            decoration: BoxDecoration(
              border: Border.all(color: Tone.lamp.withValues(alpha: 0.6)),
              borderRadius: BorderRadius.circular(5),
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    m.review.length == 1 ? '1 photo still waits for review and stays in.' : '${m.review.length} photos still wait for review and stay in.',
                    style: const TextStyle(fontSize: 13),
                  ),
                ),
                TextButton(onPressed: () => s.run('exclude_review'), child: const Text('Leave them out')),
              ],
            ),
          ),
        const SizedBox(height: 16),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
            const SizedBox(width: 8),
            FilledButton(
              onPressed: _chosen.isEmpty
                  ? null
                  : () => s.startExport([
                      for (final k in presets.keys)
                        if (_chosen.contains(k)) k,
                    ], _folder!),
              child: Text(_chosen.length > 1 ? 'Export ${_chosen.length} videos' : 'Export video'),
            ),
          ],
        ),
      ],
    );
  }

  Widget _progress(BuildContext context, ExportState e) {
    final left = e.left.round();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(
          e.running
              ? 'Exporting'
              : e.failed.isNotEmpty
              ? 'Not everything worked'
              : e.cancelled
              ? 'Export cancelled'
              : 'Export ready',
          style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w600),
        ),
        const SizedBox(height: 14),
        if (e.running) ...[
          LinearProgressIndicator(value: e.progress, minHeight: 6, borderRadius: BorderRadius.circular(3)),
          const SizedBox(height: 8),
          Text(
            '${e.items > 1 ? 'Video ${e.item} of ${e.items}. ' : ''}${(e.progress * 100).round()}% done'
            '${left > 0 ? ', about ${left < 60 ? '$left s' : '${(left / 60).ceil()} min'} left' : ''}',
            style: quiet.merge(digits),
          ),
        ],
        for (final r in e.done) _Done(r),
        for (final f in e.failed)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 4),
            child: Text(f, style: const TextStyle(color: Tone.brake, fontSize: 13)),
          ),
        const SizedBox(height: 16),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            if (e.running) ...[
              TextButton(onPressed: () => s.run('export_cancel'), child: const Text('Cancel export')),
              const SizedBox(width: 8),
              FilledButton.tonal(onPressed: () => Navigator.pop(context), child: const Text('Keep editing')),
            ] else ...[
              TextButton(onPressed: () => s.export.value = const ExportState(), child: const Text('Export another')),
              const SizedBox(width: 8),
              FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
            ],
          ],
        ),
      ],
    );
  }
}

class _Done extends StatelessWidget {
  const _Done(this.r);
  final Json r;
  @override
  Widget build(BuildContext context) {
    final path = r['path'] as String;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: [
          const Icon(Icons.check_circle_outline, size: 18, color: Tone.aurora),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(path.split(RegExp(r'[/\\]')).last, style: const TextStyle(fontSize: 13.5)),
                Text('${num_(r['seconds']).toStringAsFixed(1)} s, ${(num_(r['bytes']) / 1e6).toStringAsFixed(0)} MB, made in ${num_(r['took']).round()} s', style: quiet),
              ],
            ),
          ),
          if (Platform.isWindows) ...[
            TextButton(onPressed: () => Process.run('explorer.exe', [path]), child: const Text('Play')),
            TextButton(onPressed: () => Process.run('explorer.exe', ['/select,$path']), child: const Text('Show file')),
          ],
        ],
      ),
    );
  }
}
