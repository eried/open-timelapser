import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import 'bench.dart';
import 'controller.dart';
import 'editor.dart';
import 'engine.dart';
import 'home.dart';
import 'session.dart';
import 'style.dart';

/// Where projects and copies of photos live.
String libraryFolder([Map<String, String>? env, bool? store]) {
  final e = env ?? Platform.environment;
  if (e['OTL_LIBRARY'] case final set? when set.isNotEmpty) return set;
  // Windows deletes a Store app's AppData with the app, and the photos here may be the only ones.
  if (e['USERPROFILE'] case final home? when store ?? fromStore()) return p.join(home, 'Open Timelapser');
  final base = e['LOCALAPPDATA'] ?? e['HOME'] ?? Directory.systemTemp.path;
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

/// Folders given on the command line are opened right away.
void main(List<String> args) {
  WidgetsFlutterBinding.ensureInitialized();
  loadSettings();
  Engine? engine;
  String? trouble;
  try {
    engine = NativeEngine.start(libraryFolder());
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
      // Saves the project and lets a running export clean up after itself.
      widget.engine.stop();
      return AppExitResponse.exit;
    },
  );

  @override
  void initState() {
    super.initState();
    _life;
    final folders = widget.args.where((a) => Directory(a).existsSync()).toList();
    if (folders.isNotEmpty) scheduleMicrotask(() => _session.scan(folders));
    if (widget.args.contains('--bench')) scheduleMicrotask(() => bench(_session));
  }

  @override
  void dispose() {
    _life.dispose();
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
      child: ListenableBuilder(listenable: _session, builder: (context, _) => _session.model == null ? Home(_session) : Editor(_session)),
    ),
  );
}
