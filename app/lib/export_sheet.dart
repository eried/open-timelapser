/// Choosing what to export and watching it happen.
library;

import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'editor.dart' show shapeOf, shapes;
import 'engine.dart';
import 'session.dart';
import 'style.dart';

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
  static int _short = 1080;
  static String? _folder;

  /// Shapes to save, besides the one chosen at the top, which starts on.
  static final _extra = <String>{};
  final _off = <String>{};
  Session get s => widget.s;

  @override
  void initState() {
    super.initState();
    _folder ??= defaultFolder();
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

  /// The video's size for a short side, in a shape from the top bar.
  static (int, int) sizeFor(String shape, double aspect, int short) {
    int even(double v) => (v / 2).round() * 2;
    if (shape == 'Tiny planet') return (short, short);
    return aspect < 1 ? (short, even(short / aspect)) : (even(short * aspect), short);
  }

  static const _shorts = {720: '720p', 1080: '1080p', 1440: '1440p', 2160: '4K'};

  Widget _choose(BuildContext context) {
    final m = s.model;
    if (m == null) return const SizedBox();
    final current = shapeOf(m.view);
    // A camera path framed for a flat picture suits every flat shape, but not a tiny
    // planet's, and the other way round. The whole 360 needs no framing at all.
    final framed = shapes[current]!.$1 == 'flat' || shapes[current]!.$1 == 'wide';
    final offered = [
      for (final k in shapes.keys)
        if (k == current || (k == 'Full 360' && m.is360) || (framed && shapes[k]!.$1 == 'flat')) k,
    ];
    final picked = [
      for (final k in offered)
        if ((k == current || _extra.contains(k)) && !_off.contains(k)) k,
    ];
    void toggle(String k) => setState(() {
      final on = picked.contains(k);
      if (on && picked.length == 1) return;
      if (k == current) {
        on ? _off.add(k) : _off.remove(k);
      } else {
        on ? _extra.remove(k) : _extra.add(k);
      }
    });
    Object item(String k) {
      if (k == 'Full 360') return 'full360';
      final aspect = k == current ? num_(m.view['aspect'], 9 / 16) : shapes[k]!.$2;
      final (w, h) = sizeFor(k, aspect, _short);
      // The chosen shape keeps its lens; another flat shape is a plain picture.
      final preset = k == 'Tiny planet' ? 'planet' : (k == current ? 'vertical' : 'flat');
      final name = switch (k) {
        'Tiny planet' => 'planet',
        'Wide lens' => 'wide',
        _ => k.replaceAll(':', '-'),
      };
      return {'preset': preset, 'w': w, 'h': h, 'name': name};
    }

    final items = [for (final k in picked) item(k)];
    final sized = picked.any((k) => k != 'Full 360');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        const Text('Export', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
        Quiet('${clock(m.duration)} long, photos ${m.from + 1} to ${m.to}.'),
        const SizedBox(height: 12),
        const Text('Shapes', style: TextStyle(fontSize: 13)),
        const SizedBox(height: 6),
        Picks<String>({for (final k in offered) k: k}, picked.toSet(), toggle),
        if (!framed) const Quiet('Flat shapes need a flat framing: choose one at the top first.'),
        if (sized) ...[
          const SizedBox(height: 14),
          const Text('Size', style: TextStyle(fontSize: 13)),
          const SizedBox(height: 6),
          Choice<int>(_shorts, _short, (v) => setState(() => _short = v)),
        ],
        if (picked.contains('Full 360') && m.is360)
          const Quiet('The whole 360 keeps the photos\' own size, steadied and cleaned, for reframing in DJI Studio or another app.'),
        const SizedBox(height: 8),
        Row(
          children: [
            Expanded(
              child: Text('Save in $_folder', style: quiet, overflow: TextOverflow.ellipsis),
            ),
            TextButton(onPressed: _pick, child: const Text('Change')),
          ],
        ),
        const SizedBox(height: 16),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
            const SizedBox(width: 8),
            FilledButton(onPressed: () => s.startExport(items, _folder!), child: Text(items.length > 1 ? 'Export ${items.length} videos' : 'Export video')),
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
            child: Text(f, style: TextStyle(color: Tone.brake, fontSize: 13)),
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
          Icon(Icons.check_circle_outline, size: 18, color: Tone.aurora),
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
