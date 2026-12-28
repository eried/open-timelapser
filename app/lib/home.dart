/// Finding timelapses: recent projects, a folder or a camera card.
library;

import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/services.dart' show PlatformException;
import 'package:material_ui/material_ui.dart';

import 'controller.dart' show ControllerHome;
import 'device.dart';
import 'engine.dart';
import 'main.dart' show saveSettings;
import 'media_note.dart';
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

class Home extends StatefulWidget {
  const Home(this.session, {super.key});
  final Session session;
  @override
  State<Home> createState() => _HomeState();
}

class _HomeState extends State<Home> {
  List<Drive> _cards = const [];
  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    _look();
    onDrives(_look);
  }

  @override
  void dispose() {
    onDrives(null);
    super.dispose();
  }

  Future<void> _look({bool anew = false}) async {
    var found = const <Drive>[];
    try {
      found = await drives(anew: anew);
    } on FileSystemException {
      // A drive that went away while being looked at.
    }
    String all(List<Drive> l) => [for (final d in l) d.path].join('|');
    if (mounted && all(found) != all(_cards)) setState(() => _cards = found);
  }

  /// A phone reads folders only after its user allowed it. Says whether it may.
  Future<bool> _allowed() async {
    if (await mayRead()) return true;
    if (!mounted) return false;
    final go = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Let the app read your photos'),
        content: const Text(
          'Timelapses are whole folders of photos, on the phone or on a camera card. Android has one switch for that, called All files access. The app uses it only for the folders you open and the photos you import.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Not now')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Open settings')),
        ],
      ),
    );
    if (go == true) await askToRead();
    return false;
  }

  Future<T?> _asked<T>(Future<T?> Function() ask) async {
    try {
      return await ask();
    } on PlatformException catch (e) {
      s.notice.value = e.message;
      return null;
    }
  }

  Future<void> _pick() async {
    if (!await _allowed()) return;
    final d = await _asked(pickFolder);
    if (d != null) s.scan([d]);
  }

  Future<void> _video() async {
    if (mediaMissing(s) != null) {
      s.notice.value = 'Opening videos needs FFmpeg. How to get it is written on this page.';
      return;
    }
    if (!await _allowed()) return;
    // Phones don't know .OSV clips as videos, so any file can be picked there.
    final f = await _asked(() => pickFile('Videos and camera clips', const ['mp4', 'mov', 'm4v', 'mkv', 'avi', 'wmv', 'osv'], const ['*/*'], button: 'Open'));
    if (f != null && mounted) await VideoImport.show(context, s, f);
  }

  Future<void> _card(Drive d) async {
    if (await _allowed()) s.scan([d.path]);
  }

  /// The sets not opened before, and how many were.
  (List<Json>, int) _split(List<Json> all) {
    final ids = {
      for (final p in s.projects)
        // A second edit has a name of its own, and the same photos.
        if (p['problem'] == null) p['set'] ?? p['id'],
    };
    final found = [
      for (final f in all)
        if (!ids.contains(f['id'])) f,
    ];
    return (found, all.length - found.length);
  }

  Widget _header(BuildContext context) => Row(
    children: [
      const Expanded(child: Wordmark()),
      const PaletteButton(),
      if (onPhone)
        IconButton(
          tooltip: 'Steer a computer',
          onPressed: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const ControllerHome())),
          icon: Icon(Icons.settings_remote_outlined, size: 20, color: Tone.fog),
        ),
    ],
  );

  Widget _phoneCard(Drive d) => Container(
    margin: const EdgeInsets.only(bottom: 12),
    padding: const EdgeInsets.fromLTRB(14, 10, 10, 10),
    decoration: BoxDecoration(color: Tone.slate, borderRadius: BorderRadius.circular(7)),
    child: Row(
      children: [
        Icon(Icons.usb, color: Tone.lamp),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(d.name, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
              Text('Connected', style: quiet),
            ],
          ),
        ),
        SmallButton('Import', s.scanning ? null : () => _card(d)),
      ],
    ),
  );

  /// Opening pictures are read ahead, so a project is there the moment it is pressed.
  void _ahead() {
    for (final p in s.projects.take(6)) {
      if (p['first'] case final String f) precacheImage(FileImage(File(f)), context, onError: (_, _) {});
    }
  }

  /// What a look found, the camera's clips and the projects, in this order.
  List<Widget> _lists() => [
    ValueListenableBuilder(
      valueListenable: copying,
      builder: (_, on, _) => on ? const Column(children: [SizedBox(height: 30), LinearProgressIndicator(minHeight: 2), Quiet('Copying the video')]) : const SizedBox(),
    ),
    if (s.scanning) ...[const SizedBox(height: 30), const LinearProgressIndicator(minHeight: 2), const Quiet('Looking for timelapses')],
    if (s.sets case final all?) ...[
      // A timelapse opened before is under Recent, with its edit, not here again.
      for (final (found, known) in [_split(all)]) ...[
        const SizedBox(height: 30),
        Text(
          all.isEmpty
              ? 'No timelapses here'
              : found.isEmpty
              ? 'Nothing new here'
              : '${found.length} new ${found.length == 1 ? 'timelapse' : 'timelapses'} found',
          style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w600),
        ),
        if (all.isEmpty) const Quiet('A timelapse is three or more photos taken at a steady pace. Try the folder that holds the JPG files.'),
        if (known > 0) Quiet(known == 1 ? 'One you opened before is under Recent.' : '$known you opened before are under Recent.'),
        const SizedBox(height: 8),
        for (final f in found) _Found(s, f),
      ],
    ],
    if (s.clips.isNotEmpty || s.cutOff > 0) ...[
      const SizedBox(height: 30),
      const Text('Camera clips', style: TextStyle(fontSize: 17, fontWeight: FontWeight.w600)),
      const Quiet('Clips from an Osmo 360. Each one becomes a folder of 360 photos, its two lenses joined here.'),
      const SizedBox(height: 8),
      for (final c in s.clips) _Clip(s, c),
      if (s.cutOff > 0) Quiet(s.cutOff == 1 ? '1 clip can\'t be read: the recording was cut short.' : '${s.cutOff} clips can\'t be read: the recordings were cut short.'),
    ],
    if (s.projects.isNotEmpty) ...[
      const SizedBox(height: 34),
      const Text('Recent', style: TextStyle(fontSize: 17, fontWeight: FontWeight.w600)),
      const SizedBox(height: 10),
      for (final p in s.projects) _Recent(s, p),
    ],
  ];

  /// The same as on a computer: every way in at the top, the timelapses below.
  Widget _phone(BuildContext context) => ListView(
    padding: const EdgeInsets.fromLTRB(16, 14, 16, 28),
    children: [
      _header(context),
      const SizedBox(height: 14),
      Wrap(
        spacing: 10,
        runSpacing: 4,
        children: [
          FilledButton.icon(onPressed: s.scanning ? null : _pick, icon: const Icon(Icons.folder_open, size: 18), label: const Text('Open folder')),
          OutlinedButton.icon(onPressed: s.scanning ? null : _video, icon: const Icon(Icons.movie_outlined, size: 18), label: const Text('Video or Osmo clip')),
        ],
      ),
      const SizedBox(height: 10),
      for (final d in _cards) _phoneCard(d),
      if (_cards.isEmpty)
        Row(
          children: [
            Icon(Icons.usb, size: 18, color: Tone.fog),
            const SizedBox(width: 10),
            const Expanded(child: Quiet('Plug a camera or a card reader into the phone, and it shows up here. If the camera asks, choose file transfer.')),
          ],
        ),
      if (s.projects.isEmpty && s.sets == null && s.clips.isEmpty && !s.scanning)
        Padding(
          padding: const EdgeInsets.only(top: 24),
          child: Text('Open a folder of timelapse photos to begin, 360 or flat.', style: TextStyle(color: Tone.fog, fontSize: 15)),
        ),
      ..._lists(),
    ],
  );

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: s,
      builder: (context, _) {
        _ahead();
        return onPhone ? _phone(context) : _desk(context);
      },
    );
  }

  Widget _desk(BuildContext context) => Center(
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 1060),
      child: ListView(
        padding: const EdgeInsets.fromLTRB(28, 40, 28, 28),
        children: [
          _header(context),
          const SizedBox(height: 4),
          Text('Open a folder of timelapse photos to begin, or drop it here.', style: TextStyle(color: Tone.fog, fontSize: 15)),
          const SizedBox(height: 20),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              FilledButton.icon(onPressed: s.scanning ? null : _pick, icon: const Icon(Icons.folder_open, size: 18), label: const Text('Open folder')),
              OutlinedButton.icon(onPressed: s.scanning ? null : _video, icon: const Icon(Icons.movie_outlined, size: 18), label: const Text('Open a video')),
              for (final c in _cards) OutlinedButton.icon(onPressed: s.scanning ? null : () => _card(c), icon: const Icon(Icons.sd_card_outlined, size: 18), label: Text(c.name)),
            ],
          ),
          MediaNote(s),
          ..._lists(),
        ],
      ),
    ),
  );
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
          onTap: () => card ? showDialog<void>(context: context, builder: (_) => BringDialog(s, set)) : s.run('open', {'set': set['id']}),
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
                                errorBuilder: (_, _, _) => ColoredBox(color: Tone.ridge),
                              )
                            : ColoredBox(color: Tone.ridge),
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
                    if (card) Text('${(num_(set['bytes']) / 1e9).toStringAsFixed(1)} GB on the card', style: quiet),
                    const SizedBox(width: 14),
                    Icon(Icons.arrow_forward, size: 18, color: Tone.fog),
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

class _Clip extends StatelessWidget {
  const _Clip(this.s, this.clip);
  final Session s;
  final Json clip;

  @override
  Widget build(BuildContext context) {
    final thumb = clip['thumb'] as String?;
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Material(
        color: Tone.slate,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: Row(
          children: [
            SizedBox(
              width: 128,
              height: 64,
              child: thumb == null
                  ? ColoredBox(color: Tone.ridge)
                  : Image.file(
                      File(thumb),
                      fit: BoxFit.cover,
                      errorBuilder: (_, _, _) => ColoredBox(color: Tone.ridge),
                    ),
            ),
            const SizedBox(width: 14),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(clip['start'] as String, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
                  const SizedBox(height: 2),
                  Text(
                    '${thousands(clip['frames'] as int)} ${clip['frames'] == 1 ? 'photo' : 'photos'}${clip['guessed'] == true || clip['frames'] == 1 ? '' : ', one every ${seconds(num_(clip['interval_s']))} s'}. ${clip['name']}',
                    style: quiet,
                  ),
                ],
              ),
            ),
            OutlinedButton(onPressed: () => VideoImport.show(context, s, clip['path'] as String), child: const Text('Import and convert')),
            const SizedBox(width: 14),
          ],
        ),
      ),
    );
  }
}

/// `5` for 5.0, `0.5` for 0.5, `0.03` for a video's 1/30.
String seconds(double v) => v >= 10 || v == v.roundToDouble() ? '${v.round()}' : (v >= 1 ? v.toStringAsFixed(1) : v.toStringAsFixed(2));

class _Recent extends StatelessWidget {
  const _Recent(this.s, this.p);
  final Session s;
  final Json p;

  /// An edit that can't be opened. It can still be removed.
  Widget _problem(BuildContext context, String why) => Container(
    margin: const EdgeInsets.only(bottom: 12),
    padding: const EdgeInsets.fromLTRB(14, 10, 6, 10),
    decoration: BoxDecoration(color: Tone.slate, borderRadius: BorderRadius.circular(7)),
    child: Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(p['name'] as String, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
              const SizedBox(height: 2),
              Text('This edit can\'t be opened: $why.', style: quiet),
            ],
          ),
        ),
        ListIcon(Icons.close, 'Remove project', () => _delete(context)),
      ],
    ),
  );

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
  Widget build(BuildContext context) {
    if (p['problem'] case final String why) return _problem(context, why);
    final strip = [for (final f in (p['strip'] as List?) ?? const []) f as String];
    return Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: Material(
        color: Tone.slate,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: () => s.run('open', {'project': p['id']}),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                height: 84,
                child: strip.isEmpty
                    ? Image.file(
                        File(p['thumb'] as String),
                        fit: BoxFit.cover,
                        width: double.infinity,
                        errorBuilder: (_, _, _) => ColoredBox(color: Tone.ridge),
                      )
                    : Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (final f in strip)
                            Expanded(
                              child: Image.file(
                                File(f),
                                fit: BoxFit.cover,
                                gaplessPlayback: true,
                                errorBuilder: (_, _, _) => ColoredBox(color: Tone.ridge),
                              ),
                            ),
                        ],
                      ),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(14, 10, 6, 10),
                child: Row(
                  children: [
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            p['name'] as String,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
                          ),
                          const SizedBox(height: 2),
                          Text('${thousands(p['count'] as int)} photos over ${lengthOfNight(p)}, ${dayOf(p).split(',').first}.', style: quiet, overflow: TextOverflow.ellipsis),
                        ],
                      ),
                    ),
                    ListIcon(Icons.copy_outlined, 'Make a second edit', () => s.run('duplicate_project', {'id': p['id']})),
                    ListIcon(Icons.close, 'Remove project', () => _delete(context)),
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

/// How photos on a card are brought in, remembered for next time: copy, move or direct.
String bringHow = 'copy';

/// Where copies go. Empty is the library.
String bringTo = '';

/// Where copies go when no folder was chosen. The app's own folder on a phone goes away with
/// the app, and the copies may be the only ones, so there they go among the pictures.
String photosFolder() {
  if (bringTo.isNotEmpty || phonePictures.isEmpty) return bringTo;
  // Hundreds of near-identical photos don't belong in the gallery or its online backup.
  final f = File('$phonePictures/.nomedia');
  if (!f.existsSync()) f.createSync(recursive: true);
  return phonePictures;
}

/// Asks how to bring in photos from a card: copy, move, or open them where they are.
class BringDialog extends StatefulWidget {
  const BringDialog(this.s, this.set, {super.key});
  final Session s;
  final Json set;

  @override
  State<BringDialog> createState() => _BringDialogState();
}

class _BringDialogState extends State<BringDialog> {
  // Removing photos from the card is never chosen ahead.
  late String how = bringHow == 'move' ? 'copy' : bringHow;
  late String to = bringTo;

  static Map<String, (String, String)> get _ways => {
    'copy': ('Copy to this ${onPhone ? 'phone' : 'computer'}', 'The card stays as it is. Editing is fastest from copies.'),
    'move': ('Move to this ${onPhone ? 'phone' : 'computer'}', 'Copies each photo, checks the copy reads back the same, then removes it from the card.'),
    'direct': ('Open from the card', 'Nothing is copied. Keep the card in while you edit; it is slower.'),
  };

  Future<void> _choose() async {
    final d = await pickFolder(button: 'Use this folder');
    if (d != null) setState(() => to = d);
  }

  void _go() {
    bringHow = how;
    bringTo = to;
    saveSettings();
    Navigator.pop(context);
    final at = photosFolder();
    widget.s.run('open', {'set': widget.set['id'], 'copy': how != 'direct', if (how != 'direct' && at.isNotEmpty) 'to': at, if (how == 'move') 'move': true});
  }

  @override
  Widget build(BuildContext context) {
    final gb = (num_(widget.set['bytes']) / 1e9).toStringAsFixed(1);
    final quiet = TextStyle(fontSize: 12.5, color: Tone.fog);
    return AlertDialog(
      title: Text('Bring in ${thousands(widget.set['count'] as int)} photos, $gb GB'),
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final MapEntry(key: k, value: (name, note)) in _ways.entries)
              Semantics(
                selected: how == k,
                button: true,
                child: InkWell(
                  borderRadius: BorderRadius.circular(7),
                  onTap: () => setState(() => how = k),
                  child: Container(
                    margin: const EdgeInsets.only(bottom: 8),
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(7),
                      border: Border.all(color: how == k ? Tone.lamp : Tone.ridge, width: how == k ? 1.5 : 1),
                    ),
                    child: Row(
                      children: [
                        Icon(how == k ? Icons.radio_button_checked : Icons.radio_button_unchecked, size: 18, color: how == k ? Tone.lamp : Tone.fog),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(name, style: const TextStyle(fontWeight: FontWeight.w600)),
                              const SizedBox(height: 2),
                              Text(note, style: quiet),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            if (how != 'direct') ...[
              const SizedBox(height: 6),
              const Text('Where to', style: TextStyle(fontSize: 13)),
              const SizedBox(height: 6),
              Row(
                children: [
                  Icon(Icons.folder_outlined, size: 18, color: Tone.fog),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(to.isEmpty ? (onPhone ? 'Pictures, Open Timelapser' : 'The app\'s library') : to, style: quiet, overflow: TextOverflow.ellipsis),
                  ),
                  if (to.isNotEmpty) TextButton(onPressed: () => setState(() => to = ''), child: Text(onPhone ? 'Reset' : 'Use the library')),
                  TextButton(onPressed: _choose, child: const Text('Choose folder')),
                ],
              ),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          onPressed: _go,
          child: Text(switch (how) {
            'move' => 'Move and open',
            'direct' => 'Open',
            _ => 'Copy and open',
          }),
        ),
      ],
    );
  }
}

/// Turns a video into photos in the library, keeping one picture in every few.
class VideoImport extends StatefulWidget {
  const VideoImport(this.s, this.path, {super.key});
  final Session s;
  final String path;

  static Future<void> show(BuildContext context, Session s, String path) => showDialog(context: context, barrierDismissible: false, builder: (_) => VideoImport(s, path));

  @override
  State<VideoImport> createState() => _VideoImportState();
}

class _VideoImportState extends State<VideoImport> {
  static const _every = {1: 'Every picture', 2: '1 in 2', 5: '1 in 5', 10: '1 in 10', 30: '1 in 30'};
  int _keep = 5;
  Json? _info;

  bool get _osv => _info?['kind'] == 'osv';
  String? _problem;
  bool _running = false;

  @override
  void initState() {
    super.initState();
    try {
      final to = photosFolder();
      _info = widget.s.engine.call('video_info', {'path': widget.path, if (to.isNotEmpty) 'to': to}) as Json;
      // Every photo of a camera clip is a timelapse photo.
      if (_osv) _keep = 1;
    } on EngineError catch (e) {
      _problem = e.message;
    }
    widget.s.video.addListener(_news);
  }

  @override
  void dispose() {
    widget.s.video.removeListener(_news);
    super.dispose();
  }

  void _news() {
    final e = widget.s.video.value;
    switch (e['state']) {
      case 'done':
        Navigator.of(context).pop();
      case 'failed' || 'cancelled':
        setState(() => _running = false);
      default:
        setState(() {});
    }
  }

  void _start() {
    widget.s.video.value = const {};
    try {
      final at = photosFolder();
      widget.s.engine.call('import_video', {'path': widget.path, 'every': _keep, if (at.isNotEmpty) 'to': at});
      setState(() => _running = true);
    } on EngineError catch (e) {
      setState(() => _problem = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final i = _info;
    final frames = i == null ? 0 : (i['frames'] as num).toInt();
    final secs = i == null ? 0 : (frames / math.max(1, (i['fps'] as num).toDouble())).round();
    final e = widget.s.video.value;
    final name = widget.path.split(RegExp(r'[\\/]')).last;
    final photos = (frames / _keep).ceil();
    final few = frames > 0 && photos < 3;
    final each = i == null ? 0.0 : (i['bytes_per_photo'] != null ? num_(i['bytes_per_photo']) : num_(i['w']) * num_(i['h']) * 0.35);
    final need = photos * each;
    final free = i?['free'] == null ? null : num_(i!['free']);
    String gb(double b) => (b / 1e9).toStringAsFixed(1);
    return AlertDialog(
      title: Text(_osv ? 'Osmo clip to 360 photos' : 'Video to photos'),
      content: SizedBox(
        width: 440,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              i == null
                  ? name
                  : _osv
                  ? '$name: ${thousands(frames)} photos, ${i['guessed'] == true ? 'taken to be about ${seconds(num_(i['interval_s']))} s apart because the file has lost its date' : 'one every ${seconds(num_(i['interval_s']))} s'}, from ${i['start']}.'
                  : '$name: ${i['w']} x ${i['h']}, $frames pictures, ${secs < 120 ? '$secs s' : '${(secs / 60).round()} min'}.',
              style: const TextStyle(fontSize: 13),
            ),
            const SizedBox(height: 6),
            Quiet(
              _osv
                  ? 'Joins the two lenses into 360 photos, ${i!['w']} x ${i['h']}. They go in your library, dated as the camera took them, and the set opens like any other.'
                  : 'Keeps one picture in every few. Each becomes a photo in your library, as if a camera had taken it, and the set opens like any other.',
            ),
            const SizedBox(height: 12),
            if (_problem != null)
              Text(_problem!, style: TextStyle(color: Tone.brake, fontSize: 13))
            else if (_running) ...[
              LinearProgressIndicator(value: e['total'] == null ? null : num_(e['done']) / math.max(1, num_(e['total'])), minHeight: 6, borderRadius: BorderRadius.circular(3)),
              const SizedBox(height: 8),
              Quiet(
                _osv
                    ? (e['total'] == null ? 'Joining the two lenses' : 'Joining the two lenses, ${e['done']} of ${e['total']}')
                    : (e['total'] == null ? 'Reading the video' : 'Reading the video, ${e['done']} of ${e['total']}'),
              ),
            ] else ...[
              Choice<int>(_every, _keep, (v) => setState(() => _keep = v)),
              const SizedBox(height: 6),
              if (few)
                Text('Makes only $photos ${photos == 1 ? 'photo' : 'photos'}; a timelapse needs at least 3.', style: TextStyle(fontSize: 13, color: Tone.brake))
              else if (frames > 0)
                Quiet('Makes ${thousands(photos)} photos.'),
              if (frames > 0 && each > 0)
                Text(
                  free == null ? 'Needs about ${gb(need)} GB.' : 'Needs about ${gb(need)} GB, ${gb(free)} GB free.',
                  style: TextStyle(fontSize: 13, color: free != null && need > free ? Tone.brake : Tone.fog),
                ),
            ],
          ],
        ),
      ),
      actions: [
        if (_running)
          TextButton(onPressed: () => widget.s.run('import_video_stop'), child: const Text('Stop'))
        else ...[
          TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
          if (_problem == null) FilledButton(onPressed: few ? null : _start, child: const Text('Import and convert')),
          // The part Windows needs for most phones' videos and all camera clips.
          if (_problem?.contains('Microsoft Store') ?? false)
            FilledButton(onPressed: () => openVideo('ms-windows-store://pdp/?ProductId=9NMZLZ57R3T7'), child: const Text('Open the Store')),
        ],
      ],
    );
  }
}
