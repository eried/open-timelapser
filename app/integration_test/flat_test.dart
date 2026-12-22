/// Opens a folder of flat photos (OTL_FLAT_DIR) in the real app, photographs the panels that
/// differ from 360 photos and exports a video. Built and run like tour_test.dart, on a
/// library of its own (OTL_LIBRARY). The photo folder is only read.
library;

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/home.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final env = Platform.environment;
  final shot = env['OTL_TOUR_SHOT'];
  final out = env['OTL_TOUR_OUT'];

  testWidgets('flat', (t) async {
    final log = File('$out/log.txt')..writeAsStringSync('');
    void say(String s) => log.writeAsStringSync('${DateTime.now().toIso8601String().substring(11, 19)} $s\n', mode: FileMode.append);

    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
        await t.pump();
      }
    }

    Future<bool> until(bool Function() ok, int seconds) async {
      final end = DateTime.now().add(Duration(seconds: seconds));
      while (!ok() && DateTime.now().isBefore(end)) {
        await wait(250);
      }
      return ok();
    }

    Future<void> snap(String name) async {
      await wait(1500);
      await t.runAsync(() => Process.run(shot!, ['$out/$name.png']));
      say('shot $name');
    }

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    final s = t.widget<Home>(find.byType(Home)).session;
    s.scan([env['OTL_FLAT_DIR']!]);
    say('found: ${await until(() => find.textContaining('photos over').evaluate().isNotEmpty, 60)}');
    await wait(4000);
    await snap('a-found');

    await t.tap(find.textContaining('photos over').first, warnIfMissed: false);
    say('open: ${await until(() => s.model != null && !s.model!.busy, 300)}');
    await wait(3000);
    say('set ${s.model!.set}');
    say('view ${s.model!.view}');
    s.seekPhoto(230);
    await snap('b-editor');

    for (final k in [PanelKind.steady, PanelKind.move, PanelKind.effects, PanelKind.compare]) {
      await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last, warnIfMissed: false);
      await snap('c-${k.name}');
    }

    s.edit({
      'fx': {'star_trails': 60},
      'view': {'fov': 45.0, 'yaw': 60.0, 'pitch': 5.0, 'horizon': 0.7, 'aspect': 9 / 16},
    });
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(PanelKind.effects.icon)).last, warnIfMissed: false);
    await wait(3000);
    // Asked to look past the side of the photos: it stops there.
    say('looks at yaw ${s.engine.status().yaw} pitch ${s.engine.status().pitch} fov ${s.engine.status().fov}');
    await snap('d-tall');
    s.startExport([
      {'preset': 'vertical', 'w': 1080, 'h': 1920, 'name': '9-16'},
    ], out!);
    await wait(1500);
    say('export: ${await until(() => !s.export.value.running, 300)} ${s.export.value.done} ${s.export.value.failed}');
    await wait(1000);
    say('trouble: ${s.notice.value}');
    File('$out/done').writeAsStringSync('ok');
  });
}
