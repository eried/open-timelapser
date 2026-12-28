/// Finding timelapses: recent projects, a folder or a camera card.
library;

import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/services.dart' show PlatformException;
import 'package:material_ui/material_ui.dart';

import 'about.dart';
import 'controller.dart' show ControllerHome;
import 'device.dart';
import 'engine.dart';
import 'imports.dart';
import 'main.dart' show libraryFolder, saveSettings;
import 'media_note.dart';
import 'session.dart';
import 'style.dart';
import 'timing_editor.dart' show NumberField;

String lengthOfNight(Json set) {
  final s = ((set['last_ms'] as int) - (set['first_ms'] as int)) ~/ 1000;
  final (h, m) = (s ~/ 3600, s % 3600 ~/ 60);
  if (h > 0) return '$h h $m min';
  return m > 0 ? '$m min' : '$s s';
}

String dayOf(Json set) => dateText(DateTime.fromMillisecondsSinceEpoch(set['first_ms'] as int, isUtc: true));

/// When a clip began. The engine writes `2026-09-24 22:06`.
String startOf(Json clip) {
  final t = DateTime.tryParse('${clip['start']}');
  return t == null ? '${clip['start']}' : dateText(t);
}

String gigabytes(num bytes) => '${(bytes / 1e9).toStringAsFixed(1)} GB';

/// What a folder without a timelapse holds instead, by the endings of its files.
List<String> insteadOf(Map<String, int> others) {
  const photos = {'ARW', 'CR2', 'CR3', 'CRW', 'DNG', 'GPR', 'NEF', 'NRW', 'ORF', 'PEF', 'RAF', 'RAW', 'RW2', 'SRW', 'HEIC', 'HEIF', 'AVIF', 'WEBP', 'PNG', 'TIF', 'TIFF', 'INSP'};
  const videos = {'MP4', 'MOV', 'M4V', 'MKV', 'AVI', 'WMV'};
  var jpgs = 0, films = 0;
  final other = <MapEntry<String, int>>[];
  for (final e in others.entries) {
    final end = e.key.toUpperCase();
    if (end == 'JPG' || end == 'JPEG') jpgs += e.value;
    if (videos.contains(end)) films += e.value;
    if (photos.contains(end)) other.add(MapEntry(end, e.value));
  }
  other.sort((a, b) => b.value.compareTo(a.value));
  String many(int n, String what) => '${thousands(n)} $what${n == 1 ? '' : 's'} here';
  return [
    if (other.firstOrNull case final o?) '${many(o.value, '${o.key} photo')}. Only JPG works, so export them as JPG first.',
    if (jpgs > 0) '${many(jpgs, 'JPG photo')}, but not at a steady pace.',
    if (films > 0) '${many(films, 'video')}. Open ${films == 1 ? 'it' : 'one'} with the button above.',
  ];
}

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
      // Smaller rather than on two lines, on a narrow phone.
      const Expanded(
        child: FittedBox(fit: BoxFit.scaleDown, alignment: Alignment.centerLeft, child: Wordmark()),
      ),
      const PaletteButton(),
      IconButton(
        tooltip: 'About',
        onPressed: () => showDialog<void>(context: context, builder: (_) => AboutWindow(s)),
        icon: Icon(Icons.info_outline, size: 18, color: Tone.fog.withValues(alpha: 0.7)),
      ),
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

  /// The clips ticked for importing in one go, while they are being chosen.
  Set<String>? _ticked;

  /// What the first ticked clip says about its photos and the room for them.
  Json? _room;

  /// The clips the ticks belong to. Another look begins without any.
  List<Json>? _tickedOf;

  void _tick(Json clip, bool on) => setState(() {
    final path = clip['path'] as String;
    on ? _ticked!.add(path) : _ticked!.remove(path);
    if (on) _room ??= _ask(path);
  });

  void _untick() => setState(() => _ticked = _room = null);

  Json? _ask(String path) {
    try {
      return s.engine.call('video_info', {'path': path, ..._to}) as Json?;
    } on EngineError {
      // Its own import will say why.
      return null;
    }
  }

  static Json get _to {
    final at = photosFolder();
    return {if (at.isNotEmpty) 'to': at};
  }

  static int _photosOf(Json clip) => ((clip['frames'] as int) / keepOf(num_(clip['interval_s']))).ceil();

  /// The camera's clips, each with its own button, or with a tick to take several at once.
  List<Widget> _clips() {
    if (!identical(_tickedOf, s.clips)) _ticked = _room = null;
    _tickedOf = s.clips;
    final chosen = [for (final c in s.clips) if (_ticked?.contains(c['path']) ?? false) c];
    final n = chosen.fold(0, (a, c) => a + _photosOf(c));
    final each = num_(_room?['bytes_per_photo']);
    final free = _room?['free'] as num?;
    return [
      const SizedBox(height: 30),
      Row(
        children: [
          const Expanded(child: Text('Camera clips', style: TextStyle(fontSize: 17, fontWeight: FontWeight.w600))),
          if (s.clips.length > 1 && _ticked == null) SmallButton('Choose several', () => setState(() => _ticked = {})),
        ],
      ),
      const Quiet('Clips from an Osmo 360. Each one becomes a folder of 360 photos, its two lenses joined here.'),
      if (_ticked != null) ...[
        WhereTo(bringTo, (v) {
          bringTo = v;
          saveSettings();
          setState(() => _room = chosen.isEmpty ? null : _ask(chosen.first['path'] as String));
        }),
        Wrap(
          spacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            FilledButton(
              onPressed: chosen.isEmpty
                  ? null
                  : () {
                      s.imports.add([for (final c in chosen) {'path': c['path'], 'every': keepOf(num_(c['interval_s'])), ..._to}]);
                      _untick();
                    },
              child: Text(chosen.isEmpty ? 'Import' : 'Import ${chosen.length} ${chosen.length == 1 ? 'clip' : 'clips'}'),
            ),
            TextButton(onPressed: _untick, child: const Text('Cancel')),
            Text(
              chosen.isEmpty
                  ? 'Tick the clips to import.'
                  : '${thousands(n)} photos${each > 0 ? ', about ${gigabytes(n * each)}' : ''}${free == null ? '' : ', ${gigabytes(free)} free'}.',
              style: quiet.copyWith(color: free != null && n * each > free ? Tone.brake : null),
            ),
          ],
        ),
      ],
      const SizedBox(height: 8),
      for (final c in s.clips) _Clip(s, c, ticked: _ticked?.contains(c['path']), onTick: _photosOf(c) < 3 || s.imports.has(c['path'] as String) ? null : (v) => _tick(c, v)),
    ];
  }

  /// What a look found, the camera's clips and the projects, in this order.
  List<Widget> _lists() => [
    ValueListenableBuilder(
      valueListenable: copying,
      builder: (_, on, _) => on ? const Column(children: [SizedBox(height: 30), LinearProgressIndicator(minHeight: 2), Quiet('Copying the video')]) : const SizedBox(),
    ),
    ImportLine(s),
    if (s.scanning) ...[const SizedBox(height: 30), const LinearProgressIndicator(minHeight: 2), const Quiet('Looking for timelapses')],
    if (s.sets case final all? when all.isNotEmpty || s.clips.isEmpty) ...[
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
        if (all.isEmpty)
          for (final what in switch (insteadOf(s.others)) {
            [] => const ['A timelapse is three or more photos taken at a steady pace. Try the folder that holds the JPG files.'],
            final known => known,
          })
            Quiet(what),
        if (known > 0) Quiet(known == 1 ? 'One you opened before is under Recent.' : '$known you opened before are under Recent.'),
        const SizedBox(height: 8),
        for (final f in found) _Found(s, f),
      ],
    ],
    if (s.clips.isNotEmpty) ..._clips(),
    if (s.cutOff > 0) ...[if (s.clips.isEmpty) const SizedBox(height: 30), Quiet(s.cutOff == 1 ? '1 clip can\'t be read: the recording was cut short.' : '${s.cutOff} clips can\'t be read: the recordings were cut short.')],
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
                            '${thousands(set['count'] as int)} photos over ${lengthOfNight(set)}, one every ${seconds(num_(set['interval']))} s. '
                            '${set['is_360'] == true ? '360' : 'Flat'}, ${set['width']} x ${set['height']}.',
                            style: quiet,
                          ),
                        ],
                      ),
                    ),
                    if (card) Text('${gigabytes(num_(set['bytes']))} on the card', style: quiet),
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
  const _Clip(this.s, this.clip, {this.ticked, this.onTick});
  final Session s;
  final Json clip;

  /// Whether it is among those to import, while several are being chosen. Null otherwise.
  final bool? ticked;

  /// Null when it can't be chosen.
  final ValueChanged<bool>? onTick;

  /// What was made of it before: its project, or its folder is looked through.
  void _open() {
    final at = clip['folder'] as String? ?? '';
    String same(Object? path) => '$path'.replaceAll(r'\', '/').toLowerCase();
    final known = s.projects.where((p) => same(p['folder']) == same(at) && p['problem'] == null).firstOrNull;
    known == null ? s.scan([at]) : s.run('open', {'project': known['id']});
  }

  @override
  Widget build(BuildContext context) {
    final thumb = clip['thumb'] as String?;
    final path = clip['path'] as String;
    final (n, made) = (clip['frames'] as int, num_(clip['imported']).round());
    void bring() => VideoImport.show(context, s, path);
    final buttons = [
      if (ticked == null)
        if (s.imports.has(path))
          const Quiet('Being imported')
        else if (made > 0) ...[
          TextButton(onPressed: bring, child: const Text('Import again')),
          OutlinedButton(onPressed: _open, child: const Text('Open')),
        ] else
          OutlinedButton(onPressed: bring, child: const Text('Import and convert')),
    ];
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Material(
        color: Tone.slate,
        borderRadius: BorderRadius.circular(7),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: ticked == null || onTick == null ? null : () => onTick!(!ticked!),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  if (ticked != null) Checkbox(value: ticked, onChanged: onTick == null ? null : (v) => onTick!(v!)),
                  SizedBox(
                    width: onPhone ? 88 : 128,
                    height: 64,
                    child: thumb == null
                        ? ColoredBox(color: Tone.ridge)
                        : Image.file(
                            File(thumb),
                            fit: BoxFit.cover,
                            errorBuilder: (_, _, _) => ColoredBox(color: Tone.ridge),
                          ),
                  ),
                  SizedBox(width: onPhone ? 12 : 14),
                  Expanded(
                    child: Padding(
                      padding: const EdgeInsets.symmetric(vertical: 6),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(startOf(clip), style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
                          const SizedBox(height: 2),
                          Text('${thousands(n)} ${n == 1 ? 'photo' : 'photos'}${clip['guessed'] == true || n == 1 ? '' : ', one every ${seconds(num_(clip['interval_s']))} s'}. ${clip['name']}', style: quiet),
                          if (made > 0) Text('Imported, ${thousands(made)} ${made == 1 ? 'photo' : 'photos'}', style: quiet.copyWith(color: Tone.aurora)),
                        ],
                      ),
                    ),
                  ),
                  // A phone has no room for them beside the words.
                  if (!onPhone) ...buttons,
                  SizedBox(width: onPhone ? 8 : 14),
                ],
              ),
              if (onPhone && buttons.isNotEmpty) Padding(padding: const EdgeInsets.fromLTRB(8, 0, 8, 6), child: Wrap(spacing: 8, children: buttons)),
            ],
          ),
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

  /// Where its photos are, when the engine says so.
  String? get _place => p['folder'] as String?;

  Future<void> _delete(BuildContext context) async {
    var copies = false;
    final yes = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Remove this project?'),
        content: StatefulBuilder(
          builder: (c, set) => Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('The edit and its previews go away for good.${copies ? '' : ' Your photos stay${_place == null ? ' where they are.' : ': ${gigabytes(num_(p['bytes']))} in $_place'}'}'),
              if (p['own'] == true) ...[
                const SizedBox(height: 10),
                Toggle('Also delete its photos, ${gigabytes(num_(p['bytes']))}', copies, (v) => set(() => copies = v)),
                if (copies) Text('If they are nowhere else, they are gone for good.', style: TextStyle(color: Tone.brake, fontSize: 13)),
              ],
            ],
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Keep it')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Remove project')),
        ],
      ),
    );
    if (yes == true) {
      s.run('delete_project', {'id': p['id'], if (copies) 'copies': true});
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
                    if (_place case final at? when !onPhone) ListIcon(Icons.folder_outlined, 'Show the photos', () => openFolder(at)),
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

/// A clip being turned into photos: how far it is, and what the last one had to say. Its own
/// window says it while that is open.
class ImportLine extends StatelessWidget {
  const ImportLine(this.s, {super.key});
  final Session s;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([s.video, s.imports.shown]),
    builder: (context, _) {
      final v = s.video.value;
      final (running, said) = (v['state'] == 'running', v['message'] as String?);
      if (s.imports.shown.value || !running && said == null) return const SizedBox();
      return Padding(
        padding: const EdgeInsets.only(top: 20),
        child: Material(
          color: Tone.slate,
          borderRadius: BorderRadius.circular(7),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: running ? () => VideoImport.show(context, s, '${v['path'] ?? ''}') : null,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(14, 6, 6, 6),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(running ? importSays(v) : said!, style: digits.copyWith(fontSize: 13, color: v['state'] == 'failed' ? Tone.brake : null)),
                      ),
                      if (running) TextButton(onPressed: s.imports.stop, child: const Text('Stop')) else ListIcon(Icons.close, 'Close this message', s.imports.seen),
                    ],
                  ),
                ),
                if (running) LinearProgressIndicator(value: _part(v), minHeight: 3),
              ],
            ),
          ),
        ),
      );
    },
  );
}

/// How much of an import is done, or null while that is not known.
double? _part(Json v) => v['total'] == null ? null : num_(v['done']) / math.max(1, num_(v['total']));

/// How photos on a card are brought in, remembered for next time: copy, move or direct.
String bringHow = 'copy';

/// Where copies go. Empty is the library.
String bringTo = '';

/// Where copies go when no folder was chosen. The app's own folder on a phone goes away with
/// the app, and the copies may be the only ones, so there they go among the pictures.
String photosFolder([String? to]) {
  to ??= bringTo;
  if (to.isNotEmpty || phonePictures.isEmpty) return to;
  // Hundreds of near-identical photos don't belong in the gallery or its online backup.
  final f = File('$phonePictures/.nomedia');
  if (!f.existsSync()) f.createSync(recursive: true);
  return phonePictures;
}

/// The folder photos go to, and a way to choose another.
class WhereTo extends StatelessWidget {
  const WhereTo(this.to, this.onChanged, {super.key});

  /// Empty is the library.
  final String to;
  final ValueChanged<String> onChanged;

  Future<void> _choose() async {
    final d = await pickFolder(button: 'Use this folder');
    if (d != null) onChanged(d);
  }

  @override
  Widget build(BuildContext context) {
    final at = to.isNotEmpty ? to : (onPhone ? 'Pictures, Open Timelapser' : '${libraryFolder()}${Platform.pathSeparator}photos');
    final buttons = [
      if (to.isNotEmpty) TextButton(onPressed: () => onChanged(''), child: Text(onPhone ? 'Reset' : 'Use the library')),
      TextButton(onPressed: _choose, child: const Text('Choose folder')),
    ];
    final where = Row(
      children: [
        Icon(Icons.folder_outlined, size: 18, color: Tone.fog),
        const SizedBox(width: 8),
        Expanded(child: Text(at, style: quiet, maxLines: 2, overflow: TextOverflow.ellipsis)),
        if (!onPhone) ...buttons,
      ],
    );
    return onPhone ? Column(crossAxisAlignment: CrossAxisAlignment.start, children: [where, Wrap(children: buttons)]) : where;
  }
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
    final quiet = TextStyle(fontSize: 12.5, color: Tone.fog);
    return AlertDialog(
      // A phone held sideways has no room for all of it.
      scrollable: true,
      title: Text('Bring in ${thousands(widget.set['count'] as int)} photos, ${gigabytes(num_(widget.set['bytes']))}'),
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
              WhereTo(to, (v) => setState(() => to = v)),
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

/// Turns a video into photos, keeping one picture in every few. The work goes on when it is hidden.
class VideoImport extends StatefulWidget {
  const VideoImport(this.s, this.path, {super.key});
  final Session s;
  final String path;

  static Future<void> show(BuildContext context, Session s, String path) async {
    final i = s.imports..shown.value = s.video.value['state'] == 'running' && '${s.video.value['path'] ?? ''}' == path;
    await showDialog<void>(context: context, barrierDismissible: false, builder: (_) => VideoImport(s, path));
    // What another one had to say meanwhile is still to be read on the start page.
    if (!i.shown.value) return;
    i
      ..shown.value = false
      ..seen();
  }

  @override
  State<VideoImport> createState() => _VideoImportState();
}

class _VideoImportState extends State<VideoImport> {
  static const _every = {1: 'Every picture', 2: '1 in 2', 5: '1 in 5', 10: '1 in 10', 30: '1 in 30'};
  int _keep = 5;
  Json? _info;
  String? _problem;
  String _to = bringTo;

  /// Seconds between the photos of a clip that lost its date, as put right here.
  double? _apart;

  /// This window is about the import that goes on, not about one still to begin.
  late bool _on = s.imports.shown.value;

  Session get s => widget.s;
  Object? get _state => s.video.value['state'];
  bool get _running => _on && _state == 'running';
  bool get _osv => isClip(widget.path);

  @override
  void initState() {
    super.initState();
    if (!_on) _ask();
    s.video.addListener(_news);
  }

  @override
  void dispose() {
    s.video.removeListener(_news);
    super.dispose();
  }

  void _ask() {
    final first = _info == null;
    try {
      final to = photosFolder(_to);
      _info = s.engine.call('video_info', {'path': widget.path, if (to.isNotEmpty) 'to': to}) as Json;
      if (first && _osv) _keep = keepOf(num_(_info!['interval_s']));
      _problem = null;
    } on EngineError catch (e) {
      _problem = e.message;
    }
  }

  void _news() {
    final v = s.video.value;
    // Nothing is left to say or to choose here: it is done, or it was another one's turn that was stopped.
    if (_on && v['message'] == null && (_state == 'done' || _state == 'cancelled' && (v['path'] ?? widget.path) != widget.path)) {
      // Hidden a moment ago, it is on its way out already.
      if (ModalRoute.of(context)?.isCurrent ?? false) Navigator.of(context).pop();
      return;
    }
    setState(() {
      // Stopped or failed: it can be tried again.
      if (_on && !_running && _info == null && _problem == null && _said == null) _ask();
    });
  }

  /// What the import that ended here had to say, instead of beginning anew.
  String? get _said => _on && (_state == 'done' || _state == 'failed' && s.video.value['path'] != widget.path) ? s.video.value['message'] as String? : null;

  void _start() {
    bringTo = _to;
    saveSettings();
    final (to, busy) = (photosFolder(), _state == 'running');
    s.imports.shown.value = _on = !busy;
    s.imports.add([
      {'path': widget.path, 'every': _keep, if (to.isNotEmpty) 'to': to, if (_info?['guessed'] == true) 'interval_s': _apart ?? num_(_info!['interval_s'])},
    ]);
    // Its turn comes after the one being read, which the start page shows.
    if (busy) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final v = s.video.value;
    final options = !_running && _said == null;
    final wrong = _problem ?? (_state == 'failed' && v['path'] == widget.path ? v['message'] as String? : null);
    return AlertDialog(
      scrollable: true,
      title: Text(_osv ? 'Osmo clip to 360 photos' : 'Video to photos'),
      content: SizedBox(
        width: 440,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (_said case final said?) Text(said, style: const TextStyle(fontSize: 13)),
            if (_running) ...[
              LinearProgressIndicator(value: _part(v), minHeight: 6, borderRadius: BorderRadius.circular(3)),
              const SizedBox(height: 8),
              Quiet(importSays(v)),
            ],
            if (options) ...[
              if (_info != null) ..._about(_info!) else Text(widget.path.split(RegExp(r'[\\/]')).last, style: const TextStyle(fontSize: 13)),
              if (wrong != null) Padding(padding: const EdgeInsets.only(top: 10), child: Text(wrong, style: TextStyle(color: Tone.brake, fontSize: 13))),
              if (_info != null) ..._choices(_info!),
            ],
          ],
        ),
      ),
      actions: [
        if (_said != null) FilledButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Done')),
        if (_running) ...[
          TextButton(onPressed: s.imports.stop, child: const Text('Stop')),
          FilledButton.tonal(onPressed: () => Navigator.of(context).pop(), child: const Text('Hide')),
        ],
        if (options) ...[
          TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Cancel')),
          if (_info != null && _problem == null) FilledButton(onPressed: _few(_info!) ? null : _start, child: const Text('Import and convert')),
          // The part Windows needs for most phones' videos and all camera clips.
          if (wrong?.contains('Microsoft Store') ?? false)
            FilledButton(onPressed: () => openVideo('ms-windows-store://pdp/?ProductId=9NMZLZ57R3T7'), child: const Text('Open the Store')),
        ],
      ],
    );
  }

  static int _frames(Json i) => (i['frames'] as num).toInt();
  int _photos(Json i) => (_frames(i) / _keep).ceil();
  bool _few(Json i) => _frames(i) > 0 && _photos(i) < 3;

  /// What it is.
  List<Widget> _about(Json i) {
    final name = widget.path.split(RegExp(r'[\\/]')).last;
    final frames = _frames(i);
    final secs = (frames / math.max(1, num_(i['fps']))).round();
    final (guessed, before) = (i['guessed'] == true, num_(i['imported']).round());
    final apart = seconds(_apart ?? num_(i['interval_s']));
    return [
      Text(
        _osv
            ? '$name: ${thousands(frames)} photos, ${guessed ? 'about $apart s apart' : 'one every $apart s'}, from ${startOf(i)}.'
            : '$name: ${i['w']} x ${i['h']}, $frames pictures, ${secs < 120 ? '$secs s' : '${(secs / 60).round()} min'}.',
        style: const TextStyle(fontSize: 13),
      ),
      if (guessed) ...[
        const SizedBox(height: 10),
        Row(
          children: [
            SizedBox(
              width: 92,
              child: NumberField(label: 'Seconds between photos', value: _apart ?? num_(i['interval_s']), digits: 1, suffix: 's', onDone: (v) => setState(() => _apart = v.clamp(0.1, 3600))),
            ),
            const SizedBox(width: 10),
            const Expanded(child: Quiet('between photos is a guess, as the file has lost its date.')),
          ],
        ),
      ],
      if (before > 0) Padding(padding: const EdgeInsets.only(top: 6), child: Text('Imported before, ${thousands(before)} photos.', style: TextStyle(fontSize: 13, color: Tone.lamp))),
      const SizedBox(height: 6),
      Quiet(_osv ? 'Joins the two lenses into 360 photos, ${i['w']} x ${i['h']}.' : 'Each picture kept becomes a photo.'),
    ];
  }

  /// How many photos to make, where, and whether they fit.
  List<Widget> _choices(Json i) {
    final (frames, photos) = (_frames(i), _photos(i));
    final each = i['bytes_per_photo'] != null ? num_(i['bytes_per_photo']) : num_(i['w']) * num_(i['h']) * 0.35;
    final need = photos * each;
    final free = i['free'] as num?;
    return [
      const SizedBox(height: 12),
      Choice<int>(_every, _keep, (v) => setState(() => _keep = v)),
      const SizedBox(height: 6),
      if (_few(i))
        Text('Makes only $photos ${photos == 1 ? 'photo' : 'photos'}; a timelapse needs at least 3.', style: TextStyle(fontSize: 13, color: Tone.brake))
      else if (frames > 0)
        Quiet('Makes ${thousands(photos)} photos.'),
      if (frames > 0 && each > 0)
        Text(
          free == null ? 'Needs about ${gigabytes(need)}.' : 'Needs about ${gigabytes(need)}, ${gigabytes(free)} free.',
          style: TextStyle(fontSize: 13, color: free != null && need > free ? Tone.brake : Tone.fog),
        ),
      const SizedBox(height: 10),
      WhereTo(_to, (to) => setState(() {
        _to = to;
        _ask();
      })),
    ];
  }
}
