/// Opens the newest project, shows the phone code and waits for a phone to connect,
/// so the link can be tried with a real phone. The address is written to the file in
/// OTL_PHONE_URL; pictures of the window go through OTL_TOUR_SHOT into OTL_TOUR_OUT.
/// The run ends when the file OTL_PHONE_URL.done appears, or after three minutes.
library;

import 'dart:io';

import 'package:material_ui/material_ui.dart' show SelectableText;
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final env = Platform.environment;
  final (url, shot, out) = (env['OTL_PHONE_URL'], env['OTL_TOUR_SHOT'], env['OTL_TOUR_OUT']);

  testWidgets('phone', (t) async {
    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
        await t.pump();
      }
    }

    Future<void> snap(String name) => t.runAsync(() => Process.run(shot!, ['$out/$name.png']));

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    await t.tap(find.textContaining('photos over').first);
    await wait(10000);
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(PanelKind.move.icon)).last);
    await wait(800);
    await t.tap(find.text('Steer with your phone'));
    await wait(1500);
    final link = (t.widget(find.byType(SelectableText).last) as SelectableText).data!;
    File(url!).writeAsStringSync(link);
    await snap('phone-code');
    final done = File('$url.done');
    var n = 0;
    final end = DateTime.now().add(const Duration(minutes: 3));
    while (!done.existsSync() && DateTime.now().isBefore(end)) {
      await wait(5000);
      await snap('phone-${(++n).toString().padLeft(2, '0')}');
    }
  }, skip: url == null || shot == null || out == null, timeout: const Timeout(Duration(minutes: 5)));
}
