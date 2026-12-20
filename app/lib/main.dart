import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:material_ui/material_ui.dart';
import 'package:path/path.dart' as p;

import 'bench.dart';
import 'editor.dart';
import 'engine.dart';
import 'home.dart';
import 'session.dart';
import 'style.dart';

/// Where projects and copies of photos live.
String libraryFolder() {
  final e = Platform.environment;
  if (e['OTL_LIBRARY'] case final set? when set.isNotEmpty) return set;
  final base = e['LOCALAPPDATA'] ?? e['HOME'] ?? Directory.systemTemp.path;
  return p.join(base, 'OpenTimelapser');
}

/// Folders given on the command line are opened right away.
void main(List<String> args) {
  WidgetsFlutterBinding.ensureInitialized();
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

class App extends StatelessWidget {
  const App(this.engine, {super.key, this.trouble, this.args = const []});
  final Engine? engine;
  final String? trouble;
  final List<String> args;

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'OpenTimelapser',
    debugShowCheckedModeBanner: false,
    theme: appTheme(),
    home: Scaffold(
      body: engine == null
          ? Center(
              child: Padding(
                padding: const EdgeInsets.all(40),
                child: Text('OpenTimelapser could not start. ${trouble ?? ''}', textAlign: TextAlign.center),
              ),
            )
          : Shell(engine!, args),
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
    child: SafeArea(
      child: ListenableBuilder(listenable: _session, builder: (context, _) => _session.model == null ? Home(_session) : Editor(_session)),
    ),
  );
}
