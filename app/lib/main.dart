import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' show AppExitResponse;

import 'package:flutter/services.dart' show MethodChannel;
import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import 'bench.dart';
import 'controller.dart';
import 'device.dart';
import 'editor.dart';
import 'engine.dart';
import 'home.dart';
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

/// Choices kept between runs, such as the colours.
File settingsFile() => File(p.join(libraryFolder(), 'settings.json'));

void loadSettings() {
  try {
    final j = jsonDecode(settingsFile().readAsStringSync()) as Map;
    palette.value = Palette.values.firstWhere((v) => v.name == j['colours'], orElse: () => Palette.night);
    bringHow = j['bring_how'] as String? ?? bringHow;
    bringTo = j['bring_to'] as String? ?? bringTo;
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
      ..writeAsStringSync(jsonEncode({'colours': palette.value.name, 'bring_how': bringHow, 'bring_to': bringTo}));
  } on Object {
    // Kept for this run only.
  }
}

/// A phone's graphics share its memory, so it keeps fewer photos ready.
NativeEngine startEngine() => NativeEngine.start(libraryFolder(), room: onPhone ? 24 : 64);

/// Folders given on the command line are opened right away.
Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  await findPlaces();
  loadSettings();
  Engine? engine;
  String? trouble;
  try {
    engine = startEngine();
  } on EngineError catch (e) {
    trouble = e.message;
  } on ArgumentError {
    trouble = 'The engine file is missing. Install the app again.';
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
    child: SafeArea(
      child: ListenableBuilder(
        listenable: _session,
        // The phone's Back leaves the project first, then the app.
        builder: (context, _) => PopScope(
          canPop: _session.model == null,
          onPopInvokedWithResult: (gone, _) {
            if (!gone) _session.back();
          },
          child: _session.model == null ? Home(_session) : Editor(_session),
        ),
      ),
    ),
  );
}
