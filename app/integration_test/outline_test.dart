/// Draws the mount's outline in the real app and photographs each step. Run it on a copy of
/// the library (OTL_LIBRARY): it changes the first project's mount settings.
library;

import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart' show PanelKind;

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final shot = Platform.environment['OTL_TOUR_SHOT'];
  final out = Platform.environment['OTL_TOUR_OUT'];

  testWidgets('outline', (t) async {
    final log = File('$out/log.txt')..writeAsStringSync('');
    void say(String s) => log.writeAsStringSync('${DateTime.now().toIso8601String().substring(11, 19)} $s\n', mode: FileMode.append);

    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
        await t.pump();
      }
    }

    Future<void> snap(String name) async {
      await wait(1500);
      await t.runAsync(() => Process.run(shot!, ['$out/$name.png']));
      say('shot $name');
    }

    Future<void> tapIt(Finder f) async {
      await t.ensureVisible(f);
      await t.tap(f, warnIfMissed: false);
      await wait(400);
    }

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    await tapIt(find.textContaining('photos over').first);
    await wait(8000);
    final s = t.widget<Editor>(find.byType(Editor)).session;
    s.edit({
      'fx': {'mount_fill': 'dark', 'mount_outline': <Object>[]},
    });
    s.seekPhoto(200);
    await tapIt(find.descendant(of: find.byType(Editor), matching: find.byIcon(PanelKind.effects.icon)).last);
    await wait(1500);
    await tapIt(find.text('Draw the outline'));
    await wait(2000);
    say('drawing ${s.outlining.value}, looking ${s.engine.status().pitch}');
    await snap('a-looking-down');

    // Six corners around the car roof, then one dragged a little.
    final pad = find.byKey(const Key('outliner'));
    final r = t.getRect(pad);
    final spots = [const Offset(0.62, 0.18), const Offset(0.98, 0.42), const Offset(0.9, 0.95), const Offset(0.4, 0.98), const Offset(0.08, 0.7), const Offset(0.25, 0.3)];
    for (final p in spots) {
      await t.tapAt(r.topLeft + Offset(p.dx * r.width, p.dy * r.height));
      await wait(700);
    }
    say('corners ${s.model!.fx['mount_outline']}');
    await snap('b-corners');
    final first = r.topLeft + Offset(spots[0].dx * r.width, spots[0].dy * r.height);
    await t.timedDragFrom(first, const Offset(-30, -20), const Duration(milliseconds: 600));
    await wait(1000);
    say('after drag ${s.model!.fx['mount_outline']}');
    await snap('c-dragged');
    await tapIt(find.text('Done'));
    await wait(1500);
    await snap('d-done-black');
    s.edit({
      'fx': {'mount_fill': 'blur'},
    });
    await snap('e-soft');
    say('outliner gone: ${pad.evaluate().isEmpty}');
  });
}
