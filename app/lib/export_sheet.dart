/// Choosing what to export and watching it happen.
library;

import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'editor.dart' show asShot, shapeOf;
import 'engine.dart';
import 'main.dart' show saveSettings;
import 'media_note.dart';
import 'session.dart';
import 'style.dart';

/// What was chosen last, remembered for next time: the short side, pictures a second, the folder
/// (empty is the usual one), and also the raw video: the whole 360, without framing or camera moves.
int exportShort = 1080, exportFps = 30;
String exportTo = '';
bool exportRaw = false;

/// Where videos go unless the user picks another place.
String defaultFolder() {
  if (Platform.environment['OTL_EXPORTS'] case final set? when set.isNotEmpty) return set;
  if (phoneMovies.isNotEmpty) return phoneMovies;
  final env = Platform.environment;
  if (videosFolder(env) case final known?) return known;
  final home = env['USERPROFILE'] ?? env['HOME'];
  if (home == null) return Directory.systemTemp.path;
  for (final name in const ['Videos', 'Movies']) {
    final v = Directory('$home${Platform.pathSeparator}$name');
    if (v.existsSync()) return v.path;
  }
  return home;
}

/// How many times larger a video with [long] pixels on its longer side is than what the photos
/// show there. The view is [fov] degrees wide on that side; the photos have [pixels] for [sees]
/// degrees, all around or on a flat picture.
double enlarged(int long, double fov, double pixels, double sees, {required bool round}) {
  double half(double deg) => math.tan(deg.clamp(1, 170) * math.pi / 360);
  final each = long / 2 / half(fov);
  return each / (round ? pixels / sees * 180 / math.pi : pixels / 2 / half(sees));
}

class ExportSheet extends StatefulWidget {
  const ExportSheet(this.s, {super.key});
  final Session s;
  @override
  State<ExportSheet> createState() => _ExportSheetState();
}

class _ExportSheetState extends State<ExportSheet> {
  // A folder chosen before may be gone, or on a drive that is not there.
  late String _folder = exportTo.isNotEmpty && Directory(exportTo).existsSync() ? exportTo : defaultFolder();
  Session get s => widget.s;

  /// What the engine last said about the size of the videos, and what it was asked.
  Json? _size;
  String? _asked;

  /// The picture saved here last and what to say of its photos, or why it was not, and whether one is being saved.
  String? _picture, _poor, _trouble;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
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

  /// Changes a choice, which stays for next time.
  void _choice(VoidCallback f) {
    setState(f);
    saveSettings();
  }

  Future<void> _pick() async {
    final d = await pickFolder(button: 'Save here', from: _folder);
    if (d != null && mounted) _choice(() => _folder = exportTo = d);
  }

  /// How large the videos will be, and what is free where they go. An engine that can't say is
  /// not waited for.
  Json? _sizeOf(List<Object> items) {
    final m = s.model!;
    final ask = '$items $_folder ${m.duration} ${m.from} ${m.to}';
    if (ask != _asked) {
      _asked = ask;
      try {
        _size = s.engine.call('export_size', {'presets': items, 'folder': _folder}) as Json?;
      } on EngineError {
        _size = null;
      }
    }
    return _size;
  }

  /// Saves the picture at the playhead. A phone keeps pictures apart from videos.
  Future<void> _save(int w, int h) async {
    setState(() {
      _saving = true;
      _picture = _poor = _trouble = null;
    });
    final to = phonePictures.isEmpty || _folder != phoneMovies ? _folder : File(phonePictures).parent.path;
    try {
      final r = await s.engine.callSlow('save_picture', {'w': w, 'h': h, 'folder': to}) as Json;
      _picture = r['path'] as String;
      _poor = _damaged(r['poor']);
      if (Platform.isAndroid) await madeVideo(_picture!);
    } on EngineError catch (e) {
      _trouble = e.message;
    }
    if (mounted) setState(() => _saving = false);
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
    final (w, h) = sizeFor(shape, num_(m.view['aspect'], 9 / 16), exportShort);
    final name = switch (shape) {
      'Tiny planet' => 'planet',
      'Wide lens' => 'wide',
      asShot => 'video',
      _ => shape.replaceAll(':', '-'),
    };
    // The video as framed, and if wanted the raw one: everything set here but the
    // framing, the camera moves and the clock, to reframe in another app.
    final rate = {if (exportFps != 30) 'fps': exportFps};
    final whole = rate.isEmpty ? 'full360' : {'preset': 'full360', ...rate};
    final items = <Object>[
      if (full) whole else {'preset': shape == 'Tiny planet' ? 'planet' : 'vertical', 'w': w, 'h': h, 'name': name, ...rate},
      if (!full && exportRaw && m.is360) whole,
    ];
    final size = _sizeOf(items);
    final (bytes, free) = (num_(size?['bytes']), size?['free'] as num?);
    final fits = free == null || bytes <= free;
    // Zoomed in on the photos, a larger video gets no sharper.
    final soft = m.view['projection'] == 'flat' && enlarged(math.max(w, h), s.status.value.fov, num_(m.set[m.is360 || m.photoAspect >= 1 ? 'width' : 'height']), m.is360 ? 360 : m.photoFov, round: m.is360) > 1.5;
    final (pw, ph) = full ? ((m.set['width'] as num).round(), (m.set['height'] as num).round()) : (w, h);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        const Text('Export', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
        Quiet('${clock(m.duration)} long, photos ${m.from + 1} to ${m.to}.'),
        const SizedBox(height: 12),
        if (full)
          Quiet('The whole 360, ${onPhone ? 'as large as this phone can save it' : 'at the photos\' own size'}. Without framing, camera moves or clock.')
        else ...[
          const Text('Size', style: TextStyle(fontSize: 13)),
          const SizedBox(height: 6),
          Choice<int>(_shorts, exportShort, (v) => _choice(() => exportShort = v)),
          if (soft) const Quiet('The photos are not this sharp at this zoom.'),
        ],
        const SizedBox(height: 10),
        const Text('Pictures a second', style: TextStyle(fontSize: 13)),
        const SizedBox(height: 6),
        Choice<int>(const {30: '30', 60: '60'}, exportFps, (v) => _choice(() => exportFps = v)),
        if (!full) ...[
          if (m.is360) ...[
            const SizedBox(height: 6),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              dense: true,
              value: exportRaw,
              onChanged: (v) => _choice(() => exportRaw = v!),
              title: const Text('Also the raw 360 video', style: TextStyle(fontSize: 14)),
              subtitle: Text('Everything set here, but no framing, camera moves or clock. To reframe in DJI Studio or another app.', style: quiet),
            ),
          ],
        ],
        const SizedBox(height: 8),
        if (bytes > 0) Text(fits ? 'About ${_big(bytes)}' : '${_big(bytes)}, and ${_big(free)} is free', style: fits ? quiet : quiet.copyWith(color: Tone.brake)),
        Row(
          children: [
            Expanded(
              child: Text(_folder == phoneMovies ? 'Saves to the gallery' : 'Save in $_folder', style: quiet, overflow: TextOverflow.ellipsis),
            ),
            TextButton(onPressed: _pick, child: const Text('Change')),
          ],
        ),
        MediaNote(s, onReady: () => setState(() {})),
        if (_picture case final at?) ...[
          Row(
            children: [
              Icon(Icons.check_circle_outline, size: 18, color: Tone.aurora),
              const SizedBox(width: 10),
              Expanded(child: Text(at.split(RegExp(r'[/\\]')).last, style: const TextStyle(fontSize: 13.5), overflow: TextOverflow.ellipsis)),
              if (!onPhone) TextButton(onPressed: () => showVideo(at), child: const Text('Show file')),
            ],
          ),
          if (_poor case final why?) Text(why, style: quiet.copyWith(color: Tone.lamp)),
        ],
        if (_trouble case final why?) Text(why, style: TextStyle(color: Tone.brake, fontSize: 13)),
        const SizedBox(height: 12),
        // Beside each other where there is room.
        Wrap(
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          runSpacing: 4,
          children: [
            Tooltip(
              message: 'The picture at the playhead, at this size',
              child: TextButton(onPressed: _saving ? null : () => _save(pw, ph), child: Text(_saving ? 'Saving the picture' : 'Save this picture')),
            ),
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: mediaMissing(s) == null && fits ? () => s.startExport(items, _folder) : null,
                  child: Text(items.length > 1 ? 'Export ${items.length} videos' : 'Export video'),
                ),
              ],
            ),
          ],
        ),
      ],
    );
  }

  static String _big(num bytes) => bytes < 1e9 ? '${(bytes / 1e6).ceil()} MB' : '${(bytes / 1e9).toStringAsFixed(1)} GB';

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
              ? (e.done.isEmpty ? 'The export failed' : 'Not everything worked')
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
        Wrap(
          alignment: WrapAlignment.end,
          spacing: 8,
          children: [
            if (e.running) ...[
              TextButton(onPressed: () => s.run('export_cancel'), child: const Text('Cancel export')),
              FilledButton.tonal(onPressed: () => Navigator.pop(context), child: const Text('Keep editing')),
            ] else ...[
              TextButton(
                onPressed: () {
                  // The last one took room.
                  _asked = null;
                  s.export.value = const ExportState();
                },
                child: const Text('Export another'),
              ),
              FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
            ],
          ],
        ),
      ],
    );
  }
}

/// What is said of photos, by their numbers, that could only be shown from their small preview. Null for none.
String? _damaged(Object? numbers) {
  final n = [for (final i in numbers as List? ?? const []) i as int];
  if (n.isEmpty) return null;
  final which = switch (n.length) {
    1 => 'Photo ${n.single}',
    < 5 => 'Photos ${n.take(n.length - 1).join(', ')} and ${n.last}',
    _ => '${n.length} photos',
  };
  return '$which could not be read in full, so ${n.length > 1 ? 'their small previews are' : 'its small preview is'} used.';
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
    final less = [
      ?_damaged(r['poor']),
      if (r['soft'] == true) 'A little less sharp, as ${onPhone ? 'this phone' : 'the graphics card'} is short of memory.',
    ];
    final size = r['w'] == null ? '' : '${r['w']} x ${r['h']}${num_(r['fps'], 30) > 31 ? ', ${num_(r['fps']).round()} a second' : ''}, ';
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
                Text('$size${num_(r['seconds']).toStringAsFixed(1)} s, ${(num_(r['bytes']) / 1e6).toStringAsFixed(0)} MB, made in ${num_(r['took']).round()} s', style: quiet),
                for (final l in less) Text(l, style: quiet.copyWith(color: Tone.lamp)),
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
