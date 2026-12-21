/// Walks through the latest changes in the real app and photographs each step, as
/// tour_test does. Run it on a copy of the library (OTL_LIBRARY) with OTL_EXPORTS set,
/// because it changes how moves join and exports a few short videos.
library;

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/style.dart';

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final shot = Platform.environment['OTL_TOUR_SHOT'];
  final out = Platform.environment['OTL_TOUR_OUT'];

  testWidgets('changes', (t) async {
    final log = File('$out/log.txt').openWrite();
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
      log.writeln('shot $name');
    }

    Future<void> tapIt(Finder f) async {
      await t.ensureVisible(f);
      await t.tap(f, warnIfMissed: false);
      await wait(400);
    }

    Finder panelIcon(PanelKind k) => find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last;

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    await tapIt(find.textContaining('photos over').first);
    await wait(12000);
    final s = t.widget<Editor>(find.byType(Editor)).session;

    // Framing: the upper move covers photos 151 to 277, turned 90 degrees.
    await tapIt(panelIcon(PanelKind.move));
    s.seekPhoto(215);
    await wait(2500);
    log.writeln('help: ${find.textContaining('Where moves overlap').evaluate().length}');
    await snap('a-framing-replace');
    Future<void> join(String label, String key) async {
      await tapIt(find.text(label).first);
      s.seekPhoto(215);
      await wait(2500);
      await snap('b-framing-$key');
    }

    await join('Add on top', 'add');
    log.writeln('strength shown: ${find.text('Strength').evaluate().length}');
    await join('Mix', 'mix');
    await tapIt(find.text('Replace').first);
    await wait(1000);
    log.writeln('joins: ${(s.model!.edit['takes'] as List).map((t) => '${t['join']} ${t['strength']}').join(', ')}');

    // Timing: the usual lengths, then the typed one.
    await tapIt(panelIcon(PanelKind.speed));
    await wait(800);
    await snap('c-timing');
    await tapIt(find.text('15 s').first);
    await wait(1500);
    log.writeln('length after 15 s: ${s.model!.duration.toStringAsFixed(2)}');

    // The phone code, with the firewall note.
    await tapIt(panelIcon(PanelKind.move));
    await tapIt(find.text('Steer with your phone').first);
    await wait(2500);
    await snap('d-phone-code');
    await t.binding.handlePopRoute();
    await wait(800);

    // Export: the chosen shape, two more, at 720p.
    await tapIt(find.text('Export').first);
    await wait(1200);
    await snap('e-export-open');
    Finder pick(String k) => find.descendant(of: find.byType(Picks<String>), matching: find.text(k));
    await tapIt(pick('16:9'));
    await tapIt(pick('1:1'));
    await tapIt(find.text('720p'));
    await snap('f-export-picked');
    await tapIt(find.text('Export 3 videos'));
    final end = DateTime.now().add(const Duration(minutes: 4));
    var snapped = false;
    while (DateTime.now().isBefore(end)) {
      await wait(1000);
      final e = s.export.value;
      if (!snapped && e.running && e.item == 2) {
        await snap('g-export-running');
        snapped = true;
      }
      if (!e.running && (e.done.isNotEmpty || e.failed.isNotEmpty)) break;
    }
    final e = s.export.value;
    log.writeln('export done ${e.done.length} failed ${e.failed}');
    for (final d in e.done) {
      log.writeln('video ${d['path']}');
    }
    await snap('h-export-done');
    await log.flush();
    await log.close();
  }, skip: shot == null || out == null, timeout: const Timeout(Duration(minutes: 8)));
}
