/// Finds Osmo clips in a folder (OTL_OSV_DIR), turns the one named by OTL_OSV_NAME into 360
/// photos and opens it, photographing each step. Run it on a copy of the library
/// (OTL_LIBRARY): the photos are added to it. The clip folder is only read.
library;

import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/home.dart';
import 'package:opentimelapser/main.dart';

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final env = Platform.environment;
  final shot = env['OTL_TOUR_SHOT'];
  final out = env['OTL_TOUR_OUT'];

  testWidgets('osv', (t) async {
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
      await wait(1200);
      await t.runAsync(() => Process.run(shot!, ['$out/$name.png']));
      say('shot $name');
    }

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    final s = t.widget<Home>(find.byType(Home)).session;
    s.scan([env['OTL_OSV_DIR']!]);
    say('clips found: ${await until(() => s.clips.isNotEmpty, 180)} ${s.clips.length}');
    await snap('a-clips');

    final name = env['OTL_OSV_NAME']!;
    await t.scrollUntilVisible(find.textContaining(name), 300, scrollable: find.byType(Scrollable).first);
    await wait(800);
    final row = find.ancestor(of: find.textContaining(name), matching: find.byType(Row)).first;
    final make = find.descendant(of: row, matching: find.widgetWithText(OutlinedButton, 'Import and convert'));
    await t.ensureVisible(make);
    await wait(1000);
    await t.tap(make, warnIfMissed: false);
    await wait(1500);
    await snap('b-dialog');

    final started = DateTime.now();
    await t.tap(find.widgetWithText(FilledButton, 'Import and convert'));
    await wait(15000);
    await snap('c-joining');
    final done = await until(() => find.byType(VideoImport).evaluate().isEmpty, 1800);
    say('import done: $done in ${DateTime.now().difference(started).inSeconds} s, notice: ${s.notice.value}');
    await wait(3000);
    await snap('d-made');

    await t.tap(find.textContaining('photos over').first, warnIfMissed: false);
    await wait(12000);
    say('editor: ${find.byType(Editor).evaluate().isNotEmpty}');
    await snap('e-opened');
    File('$out/done').writeAsStringSync('ok');
  });
}
