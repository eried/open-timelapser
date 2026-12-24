/// Opens the newest project in the real app and walks through every panel, so a
/// person can see each screen with real photos. Each picture is taken from outside
/// by the command in OTL_TOUR_SHOT (tool/shot_window.cmd), given the file to write.
/// `flutter test -d windows` needs Visual Studio's CMake, so build it as the app:
///   flutter build windows --release -t integration_test/tour_test.dart
///   (or tool/build_windows.ps1's CMake step), then run the exe with
///   OTL_TOUR_SHOT=..\tool\shot_window.cmd and OTL_TOUR_OUT set to a folder.
library;

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final shot = Platform.environment['OTL_TOUR_SHOT'];
  final out = Platform.environment['OTL_TOUR_OUT'];

  testWidgets('tour', (t) async {
    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
        await t.pump();
      }
    }

    var n = 0;
    Future<void> snap(String name) async {
      await wait(1500);
      final file = '$out/${(++n).toString().padLeft(2, '0')}-$name.png';
      await t.runAsync(() => Process.run(shot!, [file]));
    }

    Future<void> tapIt(Finder f) async {
      await t.ensureVisible(f);
      await t.tap(f, warnIfMissed: false);
      await wait(300);
    }

    loadSettings();
    await t.pumpWidget(App(NativeEngine.start(libraryFolder())));
    await wait(3000);
    await snap('home');
    await tapIt(find.textContaining('photos over').first);
    await wait(12000);
    await snap('editor');
    for (final k in PanelKind.values) {
      // Photos is already open, and a second tap would close it.
      if (k != PanelKind.photos) await tapIt(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
      await wait(1500);
      await snap(k.name);
      if (k == PanelKind.compare) {
        for (final mode in ['Two photos', 'The whole night at once']) {
          final f = find.text(mode);
          if (f.evaluate().isEmpty) continue;
          await tapIt(f.first);
          await wait(4000);
          await snap('compare-${mode.split(' ').first.toLowerCase()}');
        }
      }
    }
    if (find.byTooltip('Stop comparing').evaluate().isNotEmpty) await tapIt(find.byTooltip('Stop comparing'));
    // The windows with every point. They are there once the project has some.
    for (final (k, button) in [(PanelKind.move, 'Edit all'), (PanelKind.speed, 'Edit the points')]) {
      await tapIt(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
      if (find.text(button).evaluate().isEmpty) {
        stdout.writeln('No picture of "$button": this project has no points there.');
        continue;
      }
      await tapIt(find.text(button));
      await wait(800);
      await snap('points-${k.name}');
      await tapIt(find.text('Done').last);
      await wait(500);
    }
    await tapIt(find.text('Export').first);
    await wait(1200);
    await snap('export');
    await t.binding.handlePopRoute();
    await wait(800);
    await tapIt(find.text('Photo manager').first);
    await wait(3000);
    await snap('manager');
  }, skip: shot == null || out == null, timeout: const Timeout(Duration(minutes: 5)));
}
