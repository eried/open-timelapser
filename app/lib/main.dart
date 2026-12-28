import 'dart:async';
import 'dart:convert';
import 'dart:ffi' show DynamicLibrary;
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' show AppExitResponse;

import 'package:flutter/services.dart' show MethodChannel;
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import 'bench.dart';
import 'controller.dart';
import 'device.dart';
import 'drop.dart';
import 'editor.dart';
import 'engine.dart';
import 'export_sheet.dart';
import 'home.dart';
import 'licences.dart';
import 'session.dart';
import 'style.dart';

/// Where projects and copies of photos live.
String libraryFolder([Map<String, String>? env, bool? store, bool? mac]) {
  final e = env ?? Platform.environment;
  if (e['OTL_LIBRARY'] case final set? when set.isNotEmpty) return set;
  if (phoneRoot.isNotEmpty) return phoneRoot;
  // Windows deletes a Store app's AppData with the app, and the photos here may be the only ones.
  if (e['USERPROFILE'] case final home? when store ?? fromStore()) return p.join(home, 'Open Timelapser');
  final home = e['HOME'];
  final base =
      e['LOCALAPPDATA'] ??
      (home == null
          ? Directory.systemTemp.path
          : mac ?? Platform.isMacOS
          ? p.join(home, 'Library', 'Application Support')
          : e['XDG_DATA_HOME'] ?? p.join(home, '.local', 'share'));
  return p.join(base, 'OpenTimelapser');
}

/// The Store version keeps its library elsewhere (see [libraryFolder]). At its first start it takes
/// along the edits made with the other one. The photos stay where they are, and so does the old library.
void bringOver(String from, String to) {
  final old = Directory(p.join(from, 'projects')), now = Directory(p.join(to, 'projects'));
  if (!old.existsSync() || now.existsSync()) return;
  void copy(String path, String into) {
    if (!File(path).existsSync()) return;
    Directory(p.dirname(into)).createSync(recursive: true);
    File(path).copySync(into);
  }

  // Under another name first: cut short, it begins again the next time.
  final part = Directory('${now.path}.part');
  if (part.existsSync()) part.deleteSync(recursive: true);
  for (final d in old.listSync().whereType<Directory>().where((d) => File(p.join(d.path, 'project.json')).existsSync())) {
    void take(String file) => copy(p.join(d.path, file), p.join(part.path, p.basename(d.path), file));
    take('project.json');
    // What the list of projects shows. The rest is made again when one is opened.
    final cache = Directory(p.join(d.path, 'cache'));
    final names = [if (cache.existsSync()) for (final f in cache.listSync()) p.basename(f.path)];
    final n = names.where((f) => RegExp(r'^t\d+\.jpg$').hasMatch(f)).length;
    final shown = {for (var k = 0; k < 8; k++) k * math.max(0, n - 1) ~/ 7, n ~/ 2};
    for (final f in [...names.where((f) => f.startsWith('first-')), for (final i in shown) 't${'$i'.padLeft(5, '0')}.jpg']) {
      take(p.join('cache', f));
    }
  }
  if (!part.existsSync()) return;
  if (!File(p.join(to, 'settings.json')).existsSync()) copy(p.join(from, 'settings.json'), p.join(to, 'settings.json'));
  part.renameSync(now.path);
}

/// Choices kept between runs, such as the colours.
File settingsFile() => File(p.join(libraryFolder(), 'settings.json'));

/// The choices as they are written down, and taken from there again.
Json settingsNow() => {
  'colours': palette.value.name,
  'bring_how': bringHow,
  'bring_to': bringTo,
  'export_to': exportTo,
  'export_short': exportShort,
  'export_fps': exportFps,
  'export_raw': exportRaw,
};
void useSettings(Map<Object?, Object?> j) {
  palette.value = Palette.values.firstWhere((v) => v.name == j['colours'], orElse: () => Palette.night);
  if (j['bring_how'] case final String v) bringHow = v;
  if (j['bring_to'] case final String v) bringTo = v;
  if (j['export_to'] case final String v) exportTo = v;
  if (j['export_short'] case final int v) exportShort = v;
  if (j['export_fps'] case final int v) exportFps = v;
  if (j['export_raw'] case final bool v) exportRaw = v;
}

void loadSettings() {
  try {
    useSettings(jsonDecode(settingsFile().readAsStringSync()) as Map);
  } on Object {
    // None yet.
  }
}

void saveSettings() {
  // Tests must not touch the real settings.
  if (Platform.environment.containsKey('FLUTTER_TEST')) return;
  try {
    settingsFile()
      ..parent.createSync(recursive: true)
      ..writeAsStringSync(jsonEncode(settingsNow()));
  } on Object {
    // Kept for this run only.
  }
}

/// A phone's graphics share its memory, so it keeps fewer photos ready.
NativeEngine startEngine() => NativeEngine.start(libraryFolder(), room: onPhone ? 24 : 64);

/// What to do when the engine can't be loaded. Editions of Windows without media support lack a part it needs.
String whyNotOpened({required bool mediaThere}) =>
    mediaThere ? 'The engine file is missing. Install the app again.' : 'This Windows has no media support yet. Add the Media Feature Pack in Settings, under Optional features.';

bool _mediaThere() {
  if (!Platform.isWindows) return true;
  try {
    DynamicLibrary.open('mfplat.dll');
    return true;
  } on ArgumentError {
    return false;
  }
}

/// Folders given on the command line are opened right away.
Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  registerLicences();
  await findPlaces();
  if (fromStore()) {
    try {
      bringOver(libraryFolder(null, false), libraryFolder());
    } on FileSystemException {
      // Then it begins empty, as a new one does.
    }
  }
  loadSettings();
  Engine? engine;
  String? trouble;
  try {
    engine = startEngine();
  } on EngineError catch (e) {
    trouble = e.message;
  } on ArgumentError {
    trouble = whyNotOpened(mediaThere: _mediaThere());
  }
  runApp(App(engine, trouble: trouble, args: args));
}

class App extends StatefulWidget {
  const App(this.engine, {super.key, this.trouble, this.args = const []});
  final Engine? engine;
  final String? trouble;
  final List<String> args;
  @override
  State<App> createState() => _AppState();
}

class _AppState extends State<App> {
  final _nav = GlobalKey<NavigatorState>();

  @override
  void initState() {
    super.initState();
    palette.addListener(_recolour);
    if (!Platform.isAndroid) return;
    Phone.onLink(_link);
    Phone.firstLink().then((l) {
      if (l != null) _link(l);
    });
  }

  @override
  void dispose() {
    palette.removeListener(_recolour);
    super.dispose();
  }

  /// Every widget reads its colours when built, so all of them are built again.
  void _recolour() {
    saveSettings();
    setState(() {});
    void mark(Element e) {
      e.markNeedsBuild();
      e.visitChildren(mark);
    }

    (context as Element).visitChildren(mark);
  }

  void _link(String text) {
    final a = Address.parse(text);
    if (a == null) return;
    _nav.currentState
      ?..popUntil((r) => r.isFirst)
      ..push(MaterialPageRoute<void>(builder: (_) => Controller(a)));
  }

  @override
  Widget build(BuildContext context) => MaterialApp(
    navigatorKey: _nav,
    title: 'Open Timelapser',
    debugShowCheckedModeBanner: false,
    theme: appTheme(),
    home: widget.engine == null && Platform.isAndroid
        ? const ControllerHome()
        : Scaffold(
            body: widget.engine == null
                ? Center(
                    child: Padding(
                      padding: const EdgeInsets.all(40),
                      child: Text('Open Timelapser could not start. ${widget.trouble ?? ''}', textAlign: TextAlign.center),
                    ),
                  )
                : Shell(widget.engine!, widget.args),
          ),
  );
}

class Shell extends StatefulWidget {
  const Shell(this.engine, this.args, {super.key});
  final Engine engine;
  final List<String> args;
  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> with SingleTickerProviderStateMixin {
  late final _session = Session(widget.engine, vsync: this);
  late final _life = AppLifecycleListener(
    onExitRequested: () async {
      if (_asking) return AppExitResponse.cancel;
      if (!await _mayClose()) return AppExitResponse.cancel;
      // Saves the project and lets a running export clean up after itself.
      widget.engine.stop();
      return AppExitResponse.exit;
    },
    onInactive: () => _front(false),
    onResume: () => _front(true),
  );
  bool _asking = false;

  /// On Linux and a Mac a controller is heard whichever program it is meant for.
  void _front(bool on) {
    try {
      widget.engine.call('pad', {'on': on});
    } on EngineError {
      // The app is about to close.
    }
  }

  /// Asks before work or changes would be lost.
  Future<bool> _mayClose() async {
    _session.sendStep();
    String? why = _session.lost;
    if (why == null) {
      try {
        widget.engine.call('close');
        return true;
      } on EngineError catch (e) {
        why = e.message;
      }
    }
    if (!mounted) return true;
    _asking = true;
    final close = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Close the app?'),
        content: Text(why!),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, true), child: const Text('Close anyway')),
          FilledButton(onPressed: () => Navigator.pop(c, false), child: const Text('Keep it open')),
        ],
      ),
    );
    _asking = false;
    return close == true;
  }

  @override
  void initState() {
    super.initState();
    _life;
    final folders = widget.args.where((a) => Directory(a).existsSync()).toList();
    if (folders.isNotEmpty) scheduleMicrotask(() => _session.scan(folders));
    if (widget.args.contains('--bench')) scheduleMicrotask(() => bench(_session, folder: folders.isNotEmpty));
    if (!onPhone) return;
    const MethodChannel('opentimelapser/pad').setMethodCallHandler((c) async {
      final a = c.arguments as List?;
      widget.engine.pad(a?[0] as String?, [for (final v in (a?[1] as List?) ?? const []) (v as num).toDouble()], (a?[2] as int?) ?? 0);
    });
    // The headphones were pulled out, or a call came in.
    _sound.setMethodCallHandler((_) async {
      if (_session.status.value.playing) _session.run('play', {'on': false});
    });
    _session.status.addListener(_tellSound);
    // A song may also be chosen while it plays.
    _session.addListener(_tellSound);
    for (final l in _work) {
      l.addListener(_tellWork);
    }
  }

  static const _sound = MethodChannel('opentimelapser/sound');
  bool _sounds = false;

  /// While the song plays, a phone keeps other sound quiet and listens for the headphones.
  void _tellSound() {
    final on = _session.status.value.playing && _session.model?.music['path'] != null;
    if (on == _sounds) return;
    _sounds = on;
    _sound.invokeMethod<void>('plays', on);
  }

  late final List<Listenable> _work = [_session, _session.export, _session.video];

  /// Long work goes on with the screen off, and the phone's notifications say how far it is.
  void _tellWork() {
    final (e, v) = (_session.export.value, _session.video.value);
    if (e.running) return working(e.note ?? 'Exporting the video', part: e.progress, ask: true);
    if (v['state'] == 'running') return working('Reading the video', part: num_(v['done']) / math.max(1, num_(v['total'])), ask: true);
    working(_session.working);
  }

  @override
  void dispose() {
    _life.dispose();
    if (onPhone) {
      for (final l in _work) {
        l.removeListener(_tellWork);
      }
      _session.status.removeListener(_tellSound);
      _session.removeListener(_tellSound);
    }
    _session.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Notices(
    _session.notice,
    detail: () {
      final d = _session.noticeDetail;
      _session.noticeDetail = null;
      return d;
    },
    action: () {
      final a = _session.noticeAction;
      _session.noticeAction = null;
      return a;
    },
    child: SafeArea(
      child: ListenableBuilder(
        listenable: _session,
        // The phone's Back leaves the project first, then the app.
        builder: (context, _) => PopScope(
          canPop: _session.model == null,
          onPopInvokedWithResult: (gone, _) {
            if (!gone) _session.back();
          },
          child: Drops(_session, child: _session.model == null ? Home(_session) : Editor(_session)),
        ),
      ),
    ),
  );
}
