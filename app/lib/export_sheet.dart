/// Choosing what to export and watching it happen.
library;

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'editor.dart' show asShot, shapeOf;
import 'engine.dart';
import 'media_note.dart';
import 'session.dart';
import 'style.dart';

/// Where videos go unless the user picks another place.
String defaultFolder() {
  if (Platform.environment['OTL_EXPORTS'] case final set? when set.isNotEmpty) return set;
  if (phoneMovies.isNotEmpty) return phoneMovies;
  final home = Platform.environment['USERPROFILE'] ?? Platform.environment['HOME'];
  if (home == null) return Directory.systemTemp.path;
  for (final name in const ['Videos', 'Movies']) {
    final v = Directory('$home${Platform.pathSeparator}$name');
    if (v.existsSync()) return v.path;
  }
  return home;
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

  /// Also the raw video: the whole 360, without framing or camera moves.
  static bool _raw = false;
  Session get s => widget.s;

  @override
  void initState() {
    super.initState();
    _folder ??= defaultFolder();
    s.exportOpen = true;
  }

  @override
  void dispose() {
    final s = this.s..exportOpen = false;
    // Results that were shown are old news the next time.
    scheduleMicrotask(() {
      if (!s.export.value.running) s.export.value = const ExportState();
    });
    super.dispose();
  }

  Future<void> _pick() async {
    final d = await pickFolder(button: 'Save here', from: _folder);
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
    final shape = shapeOf(m);
    final full = shape == 'Full 360';
    final (w, h) = sizeFor(shape, num_(m.view['aspect'], 9 / 16), _short);
    final name = switch (shape) {
      'Tiny planet' => 'planet',
      'Wide lens' => 'wide',
      asShot => 'video',
      _ => shape.replaceAll(':', '-'),
    };
    // The video as framed, and if wanted the raw one: everything set here but the
    // framing, the camera moves and the clock, to reframe in another app.
    final items = <Object>[
      if (full) 'full360' else {'preset': shape == 'Tiny planet' ? 'planet' : 'vertical', 'w': w, 'h': h, 'name': name},
      if (!full && _raw && m.is360) 'full360',
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        const Text('Export', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
        Quiet('${clock(m.duration)} long, photos ${m.from + 1} to ${m.to}.'),
        const SizedBox(height: 12),
        if (full)
          Quiet(onPhone ? 'The whole 360, as large as this phone can save it, for reframing in another app.' : 'The whole 360 at the photos\' own size, for reframing in DJI Studio or another app.')
        else ...[
          const Text('Size', style: TextStyle(fontSize: 13)),
          const SizedBox(height: 6),
          Choice<int>(_shorts, _short, (v) => setState(() => _short = v)),
          if (m.is360) ...[
            const SizedBox(height: 6),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              dense: true,
              value: _raw,
              onChanged: (v) => setState(() => _raw = v!),
              title: const Text('Also the raw 360 video', style: TextStyle(fontSize: 14)),
              subtitle: Text('Everything set here, but no framing, camera moves or clock. To reframe in DJI Studio or another app.', style: quiet),
            ),
          ],
        ],
        const SizedBox(height: 8),
        Row(
          children: [
            Expanded(
              child: Text(_folder == phoneMovies ? 'Saves to the gallery' : 'Save in $_folder', style: quiet, overflow: TextOverflow.ellipsis),
            ),
            TextButton(onPressed: _pick, child: const Text('Change')),
          ],
        ),
        MediaNote(s, onReady: () => setState(() {})),
        const SizedBox(height: 16),
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
            const SizedBox(width: 8),
            FilledButton(onPressed: mediaMissing(s) == null ? () => s.startExport(items, _folder!) : null, child: Text(items.length > 1 ? 'Export ${items.length} videos' : 'Export video')),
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
            e.note ??
                '${e.items > 1 ? 'Video ${e.item} of ${e.items}. ' : ''}${(e.progress * 100).round()}% done'
                    '${left > 0 ? ', about ${left < 60 ? '$left s' : '${(left / 60).ceil()} min'} left' : ''}',
            style: quiet.merge(digits),
          ),
        ],
        for (final r in e.done) _Done(s, r),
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

class _Done extends StatefulWidget {
  const _Done(this.s, this.r);
  final Session s;
  final Json r;
  @override
  State<_Done> createState() => _DoneState();
}

class _DoneState extends State<_Done> {
  Json get r => widget.r;

  /// The video's address in the phone's gallery.
  String? _address;

  @override
  void initState() {
    super.initState();
    widget.s.gallery[r['path']]?.then((a) {
      if (mounted) setState(() => _address = a);
    });
  }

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
          if (_address case final a?) ...[
            TextButton(onPressed: () => playVideo(a), child: const Text('Play')),
            TextButton(onPressed: () => shareVideo(a), child: const Text('Share')),
          ],
          if (!onPhone) ...[
            TextButton(onPressed: () => openVideo(path), child: const Text('Play')),
            TextButton(onPressed: () => showVideo(path), child: const Text('Show file')),
          ],
        ],
      ),
    );
  }
}
